// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

mod cpu;
mod deadlines;
mod descriptor;
#[cfg(feature = "graph-bfs-http")]
mod graph_http;
mod select;
mod stream_file;
#[cfg(feature = "thumbnailer-http")]
mod thumbnail_http;
#[cfg(feature = "worker-http")]
mod transport;
#[cfg(feature = "worker-http")]
mod worker;

use alloc::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
    vec::Vec,
};
use core::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use aster_libos::{AppExitCode, net::ReadinessNotifier};
#[cfg(not(feature = "worker-http"))]
use ostd::sync::WaitQueue;
use ostd::{
    arch::cpu::context::{FsBase, UserContext},
    irq::DisabledLocalIrqGuard,
    mm::{
        CachePolicy, FallibleVmRead, FrameAllocOptions, MAX_USERSPACE_VADDR, PageFlags,
        PageProperty, UFrame, VmIo, VmSpace, tlb::TlbFlushOp,
    },
    sync::{Mutex, Waiter, Waker},
    task::{TaskOptions, disable_preempt},
    user::{ReturnReason, UserContextApi, UserMode, UserModeHooks},
};
use xmas_elf::{ElfFile, program::Type};

const PAGE: usize = 4096;
const HEAP: usize = 0x1000_0000;
const HEAP_END: usize = 0x1400_0000;
const MMAP: usize = 0x2000_0000;
const MMAP_END: usize = 0x3000_0000;
const STACK: usize = 0x7000_0000;
const ARCH_SET_FS: usize = 0x1002;
const CLONE_MEMCACHED_THREAD: usize = 0x7d0f00;
const WORKER_LIMIT: u32 = 32;
const UDP_SEND_BUDGET: usize = 32;
const REALTIME_EPOCH: u64 = 1_700_000_000;
const IMAGE_SIZE: usize = include_bytes!("../memcached").len();

#[cfg(not(any(
    feature = "graph-bfs",
    feature = "iperf3",
    feature = "redis",
    feature = "sqlite",
    feature = "thumbnailer",
    feature = "worker-http"
)))]
const APP_ARGS: &[&[u8]] = &[
    b"memcached\0",
    b"-l\0",
    b"10.0.2.15\0",
    b"-p\0",
    b"11211\0",
    b"-U\0",
    b"0\0",
];
#[cfg(feature = "redis")]
const APP_ARGS: &[&[u8]] = &[
    b"redis-server\0",
    b"--bind\0",
    b"10.0.2.15\0",
    b"--protected-mode\0",
    b"no\0",
    b"--save\0",
    b"\0",
    b"--appendonly\0",
    b"no\0",
    b"--maxclients\0",
    b"128\0",
];
#[cfg(feature = "iperf3")]
const APP_ARGS: &[&[u8]] = &[
    b"iperf3\0",
    b"-s\0",
    b"-B\0",
    b"10.0.2.15\0",
    b"--one-off\0",
    b"--forceflush\0",
];

#[cfg(feature = "sqlite")]
fn volume_args() -> &'static [&'static [u8]] {
    if cfg!(feature = "nginx") {
        return &[b"nginx\0", b"-c\0", b"/volume/nginx.conf\0"];
    }
    if cfg!(feature = "sqlite-speedtest") {
        return &[b"speedtest1\0", b"1\0", b"65536\0", b"/volume/probe.db\0"];
    }
    if ostd::boot::boot_info()
        .kernel_cmdline
        .split_ascii_whitespace()
        .any(|arg| arg == "libos.sqlite_memory=1")
    {
        &[b"sqlite\0", b":memory:\0"]
    } else {
        &[b"sqlite\0", b"/volume/probe.db\0"]
    }
}

#[cfg(feature = "thumbnailer")]
const APP_ARGS: &[&[u8]] = &[b"thumbnail\0", b"200\0", b"200\0", b"--hex\0"];
#[cfg(feature = "thumbnailer-http")]
const APP_ARGS: &[&[u8]] = &[b"thumbnail\0", b"--worker\0"];
#[cfg(feature = "graph-bfs-http")]
const APP_ARGS: &[&[u8]] = &[b"graph-bfs\0", b"--worker\0"];
#[cfg(feature = "thumbnailer")]
const APP_STDIN: Option<&[u8]> = Some(include_bytes!("../input.jpg"));
#[cfg(not(feature = "thumbnailer"))]
const APP_STDIN: Option<&[u8]> = None;

#[repr(align(8))]
struct AlignedImage([u8; IMAGE_SIZE]);

static IMAGE: AlignedImage = AlignedImage(*include_bytes!("../memcached"));

struct Activate<'a>(&'a Arc<VmSpace>, FsBase);

impl UserModeHooks for Activate<'_> {
    fn pre_user_run(&self, guard: &DisabledLocalIrqGuard) {
        self.0.activate(guard);
        self.1.load();
        cpu::UserCpu::before_user_run(guard);
    }
}

fn map_page(
    space: &VmSpace,
    address: usize,
    page: &[u8],
    offset: usize,
    flags: PageFlags,
) -> Result<(), ()> {
    let frame: UFrame = FrameAllocOptions::new()
        .alloc_frame()
        .map_err(|_| ())?
        .into();
    frame.write_bytes(offset, page).map_err(|_| ())?;
    map_frame(space, address, frame, flags)
}

fn map_frame(space: &VmSpace, address: usize, frame: UFrame, flags: PageFlags) -> Result<(), ()> {
    let preempt = disable_preempt();
    let mut cursor = space
        .cursor_mut(&preempt, &(address..address + PAGE))
        .map_err(|_| ())?;
    if cursor.query().map_err(|_| ())?.1.is_some() {
        return Err(());
    }
    cursor.map(frame, PageProperty::new_user(flags, CachePolicy::Writeback));
    Ok(())
}

fn map_zeroed(space: &VmSpace, start: usize, end: usize, flags: PageFlags) -> Result<(), ()> {
    for address in (start..end).step_by(PAGE) {
        if map_page(space, address, &[], 0, flags).is_err() {
            if address != start {
                unmap(space, start, address);
            }
            return Err(());
        }
    }
    Ok(())
}

fn unmap(space: &VmSpace, start: usize, end: usize) {
    let preempt = disable_preempt();
    space
        .cursor_mut(&preempt, &(start..end))
        .unwrap()
        .unmap(end - start);
}

fn load_image(space: &VmSpace) -> Result<(usize, usize, usize, usize), ()> {
    let image = &IMAGE.0;
    let elf = ElfFile::new(image).map_err(|_| ())?;
    let header = elf.header.pt2;
    let ph_offset = header.ph_offset() as usize;
    let phent = header.ph_entry_size() as usize;
    let phnum = header.ph_count() as usize;
    let ph_end = ph_offset.checked_add(phent * phnum).ok_or(())?;
    if phent != 56 || ph_offset % 8 != 0 || ph_end > image.len() {
        return Err(());
    }
    let entry = header.entry_point() as usize;
    let mut ph_address = None;
    let mut executable_entry = false;
    for segment in elf.program_iter() {
        let segment_type = segment.get_type();
        if matches!(segment_type, Ok(Type::Interp | Type::Dynamic)) {
            return Err(());
        }
        if segment_type != Ok(Type::Load) || segment.mem_size() == 0 {
            continue;
        }
        let start = segment.virtual_addr() as usize;
        let file_offset = segment.offset() as usize;
        let file_end = file_offset
            .checked_add(segment.file_size() as usize)
            .ok_or(())?;
        let data_end = start.checked_add(segment.file_size() as usize).ok_or(())?;
        let memory_end = start.checked_add(segment.mem_size() as usize).ok_or(())?;
        if file_end > image.len() || data_end > memory_end || start < PAGE || memory_end > HEAP {
            return Err(());
        }
        if ph_offset >= file_offset && ph_end <= file_end {
            ph_address = Some(start + ph_offset - file_offset);
        }
        let access = segment.flags();
        let mut flags = PageFlags::empty();
        flags.set(PageFlags::R, access.is_read());
        flags.set(PageFlags::W, access.is_write());
        flags.set(PageFlags::X, access.is_execute());
        if flags.contains(PageFlags::W | PageFlags::X) {
            return Err(());
        }
        executable_entry |= access.is_execute() && (start..data_end).contains(&entry);

        for address in (start / PAGE * PAGE..memory_end).step_by(PAGE) {
            let segment_start = start.max(address);
            let segment_end = data_end.min(address + PAGE);
            if segment_start < segment_end {
                let from = file_offset + segment_start - start;
                let until = from + segment_end - segment_start;
                map_page(
                    space,
                    address,
                    &image[from..until],
                    segment_start - address,
                    flags,
                )?;
            } else {
                map_page(space, address, &[], 0, flags)?;
            }
        }
    }
    if !executable_entry {
        return Err(());
    }
    Ok((entry, ph_address.ok_or(())?, phent, phnum))
}

fn run() -> AppExitCode {
    let space = Arc::new(VmSpace::new());
    let Ok((entry, phdr, phent, phnum)) = load_image(&space) else {
        ostd::early_println!("cannot map the embedded static ELF");
        return AppExitCode::Failure;
    };
    // User mappings have no demand paging. Let OSTD recover faulting copies
    // through its exception table and report an error to the syscall adapter.
    ostd::mm::fault::inject_user_page_fault_handler(|_| Err(()));
    #[cfg(not(any(feature = "graph-bfs", feature = "sqlite")))]
    let args = APP_ARGS;
    #[cfg(feature = "sqlite")]
    let args = volume_args();
    #[cfg(feature = "graph-bfs")]
    let graph_args: [&[u8]; 3] = {
        let size: &[u8] = match ostd::boot::boot_info()
            .kernel_cmdline
            .split_ascii_whitespace()
            .find_map(|arg| arg.strip_prefix("libos.graph_bfs_size="))
        {
            None | Some("10") => b"10\0",
            Some("10000") => b"10000\0",
            Some("100000") => b"100000\0",
            Some(_) => {
                ostd::early_println!("libos.graph_bfs_size must be 10, 10000, or 100000");
                return AppExitCode::Failure;
            }
        };
        [b"graph-bfs\0", size, b"42\0"]
    };
    #[cfg(feature = "graph-bfs")]
    let args = &graph_args[..];
    let args_offset = PAGE - args.iter().map(|arg| arg.len()).sum::<usize>();
    let mut words = alloc::vec![args.len()];
    let mut offset = STACK + args_offset;
    for arg in args {
        words.push(offset);
        offset += arg.len();
    }
    words.extend([
        0, 0, 3, phdr, 4, phent, 5, phnum, 6, PAGE, 9, entry, 11, 1000, 12, 1000, 13, 1000, 14,
        1000, 0, 0,
    ]);
    let mut stack: Vec<u8> = words.into_iter().flat_map(usize::to_ne_bytes).collect();
    stack.resize(args_offset, 0);
    stack.extend(args.iter().flat_map(|arg| arg.iter().copied()));
    let stack_pages = if cfg!(any(
        feature = "redis",
        feature = "nginx",
        feature = "sqlite-speedtest"
    )) {
        256
    } else {
        8
    };
    if map_page(&space, STACK, &stack, 0, PageFlags::RW).is_err()
        || map_zeroed(&space, STACK - stack_pages * PAGE, STACK, PageFlags::RW).is_err()
    {
        return AppExitCode::Failure;
    }
    let mut context = UserContext::default();
    context.set_instruction_pointer(entry);
    context.set_stack_pointer(STACK);
    #[cfg(feature = "worker-http")]
    let worker = Arc::new(worker::Worker::new());
    let files = descriptor::Files::new(APP_STDIN);
    #[cfg(feature = "nginx")]
    let files = {
        let mut files = files;
        if let Err(error) = files.prepare_nginx() {
            ostd::early_println!("NGINX RAMFS initialization failed: {}", error);
            return AppExitCode::Failure;
        }
        files
    };
    let threads = Arc::new(Threads {
        next_id: AtomicU32::new(0),
        live_workers: AtomicU32::new(0),
        futexes: Mutex::new(BTreeMap::new()),
        memory: Mutex::new(Memory {
            heap: HEAP,
            free_mappings: BTreeMap::from([(MMAP, MMAP_END)]),
        }),
        signal_actions: Mutex::new([[0; 4]; 65]),
        nofile: Mutex::new([descriptor::FD_LIMIT as u64; 2]),
        files: Mutex::new(files),
        changes: ReadinessNotifier::default(),
        deadlines: deadlines::Deadlines::new(),
        #[cfg(feature = "worker-http")]
        worker: worker.clone(),
    });
    cpu::UserCpu::install();
    #[cfg(not(feature = "worker-http"))]
    let exit = Arc::new((Mutex::new(None), WaitQueue::new()));
    #[cfg(not(feature = "worker-http"))]
    let user_exit = exit.clone();
    #[cfg(feature = "worker-http")]
    let user_worker = worker.clone();
    let task = TaskOptions::new(move || {
        let status = execute(space, threads, context, FsBase::default(), 1, None, 0);
        #[cfg(not(feature = "worker-http"))]
        {
            *user_exit.0.lock() = Some(status);
            user_exit.1.wake_one();
        }
        #[cfg(feature = "worker-http")]
        {
            let _ = status;
            user_worker.stop();
        }
    })
    .local_data(cpu::UserCpu::new())
    .spawn();
    if task.is_err() {
        return AppExitCode::Failure;
    }
    #[cfg(not(feature = "worker-http"))]
    return exit.1.wait_until(|| exit.0.lock().take());
    #[cfg(feature = "thumbnailer-http")]
    return thumbnail_http::serve(&worker);
    #[cfg(feature = "graph-bfs-http")]
    graph_http::serve(&worker)
}

struct Threads {
    next_id: AtomicU32,
    live_workers: AtomicU32,
    futexes: Mutex<BTreeMap<usize, VecDeque<Arc<Waker>>>>,
    memory: Mutex<Memory>,
    signal_actions: Mutex<[[u64; 4]; 65]>,
    nofile: Mutex<[u64; 2]>,
    files: Mutex<descriptor::Files>,
    changes: ReadinessNotifier,
    deadlines: deadlines::Deadlines,
    #[cfg(feature = "worker-http")]
    worker: Arc<worker::Worker>,
}

struct Memory {
    heap: usize,
    free_mappings: BTreeMap<usize, usize>,
}

impl Memory {
    fn map(&mut self, space: &VmSpace, length: usize, flags: PageFlags) -> Result<usize, ()> {
        self.allocate_mapping(length, |start| {
            map_zeroed(space, start, start + length, flags)
        })
    }

    fn map_shared(
        &mut self,
        space: &VmSpace,
        frames: &[UFrame],
        flags: PageFlags,
    ) -> Result<usize, ()> {
        self.allocate_mapping(frames.len() * PAGE, |start| {
            for (index, frame) in frames.iter().enumerate() {
                let address = start + index * PAGE;
                if map_frame(space, address, frame.clone(), flags).is_err() {
                    if index != 0 {
                        unmap(space, start, address);
                    }
                    return Err(());
                }
            }
            Ok(())
        })
    }

    fn allocate_mapping(
        &mut self,
        length: usize,
        map: impl FnOnce(usize) -> Result<(), ()>,
    ) -> Result<usize, ()> {
        let (&start, &end) = self
            .free_mappings
            .iter()
            .find(|(start, end)| **end - **start >= length)
            .ok_or(())?;
        map(start)?;
        self.free_mappings.remove(&start);
        if start + length < end {
            self.free_mappings.insert(start + length, end);
        }
        Ok(start)
    }

    fn release(&mut self, mut start: usize, mut end: usize) {
        while let Some((&free_start, &free_end)) = self
            .free_mappings
            .range(..=end)
            .rev()
            .find(|(_, free_end)| **free_end >= start)
        {
            self.free_mappings.remove(&free_start);
            start = start.min(free_start);
            end = end.max(free_end);
        }
        self.free_mappings.insert(start, end);
    }
}

struct WorkerSlot(Arc<Threads>);

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        self.0.live_workers.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Threads {
    fn socket_io(
        &self,
        fd: i32,
        mut operation: impl FnMut(&mut descriptor::Files) -> isize,
    ) -> isize {
        let mut files = self.files.lock();
        let result = operation(&mut files);
        if result != -11 {
            return result;
        }
        let Some(source) = files.blocking_io_source(fd) else {
            return result;
        };
        drop(files);

        let (waiter, waker) = Waiter::new_pair();
        loop {
            let _changes = self.changes.register(&waker);
            let _socket = source.register(&waker);
            let mut files = self.files.lock();
            if !files
                .blocking_io_source(fd)
                .is_some_and(|current| source.same_source(&current))
            {
                return -11;
            }
            let result = operation(&mut files);
            drop(files);
            if result != -11 {
                return result;
            }
            waiter.wait();
        }
    }

    fn wait_events(
        &self,
        space: &VmSpace,
        epoll: i32,
        address: usize,
        limit: usize,
        timeout_ms: i32,
    ) -> isize {
        let deadline = (timeout_ms >= 0)
            .then(|| aster_libos::time::monotonic() + Duration::from_millis(timeout_ms as u64));
        let (waiter, waker) = Waiter::new_pair();
        loop {
            let _changes = self.changes.register(&waker);
            let notifiers = self.files.lock().notifiers(epoll);
            let _sockets: Vec<_> = notifiers
                .iter()
                .map(|source| source.register(&waker))
                .collect();
            if let Some(ready) = self.files.lock().ready(epoll, space, address, limit) {
                return ready;
            }
            if deadline.is_some_and(|deadline| aster_libos::time::monotonic() >= deadline) {
                return 0;
            }
            self.deadlines.wait(&waiter, &waker, deadline);
        }
    }

    fn send_message(&self, space: &VmSpace, fd: i32, address: usize) -> Result<isize, isize> {
        let header_address = address.checked_add(16).ok_or(-14isize)?;
        let mut header = space.reader(header_address, 16).map_err(|_| -14isize)?;
        let iov = header.read_val::<usize>().map_err(|_| -14isize)?;
        let count = header.read_val::<usize>().map_err(|_| -14isize)?;
        if count > 1024 {
            return Err(-90);
        }
        self.write_vectors(space, fd, iov, count)
    }

    fn write_vectors(
        &self,
        space: &VmSpace,
        fd: i32,
        iov: usize,
        count: usize,
    ) -> Result<isize, isize> {
        let vectors = read_iovecs(space, iov, count)?;

        // Keep the descriptor table locked so a close and re-open cannot
        // redirect the remaining vectors to a different connection.
        let mut files = self.files.lock();
        let mut transferred = 0;
        for (base, length) in vectors {
            let sent = files.write(space, fd, base, length, &self.changes);
            if sent < 0 {
                return if transferred == 0 {
                    Err(sent)
                } else {
                    Ok(transferred)
                };
            }
            transferred += sent;
            if sent as usize != length {
                break;
            }
        }
        Ok(transferred)
    }

    fn read_vectors(
        &self,
        space: &VmSpace,
        fd: i32,
        iov: usize,
        count: usize,
    ) -> Result<isize, isize> {
        let vectors = read_iovecs(space, iov, count)?;
        let mut files = self.files.lock();
        let mut transferred = 0;
        for (base, length) in vectors {
            if length == 0 {
                continue;
            }
            let received = files.read(space, fd, base, length);
            if received < 0 {
                return if transferred == 0 {
                    Err(received)
                } else {
                    Ok(transferred)
                };
            }
            transferred += received;
            if received as usize != length {
                break;
            }
        }
        if transferred > 0 {
            self.changes.notify();
        }
        Ok(transferred)
    }

    fn futex_wait(&self, space: &VmSpace, address: usize, expected: u32, timeout: usize) -> isize {
        let deadline = if timeout == 0 {
            None
        } else {
            match read_duration(space, timeout) {
                Ok(duration) => match aster_libos::time::monotonic().checked_add(duration) {
                    Some(deadline) => Some(deadline),
                    None => return -22,
                },
                Err(errno) => return errno,
            }
        };
        let (waiter, waker) = Waiter::new_pair();
        {
            let mut table = self.futexes.lock();
            let Ok(word) = space
                .reader(address, 4)
                .and_then(|reader| reader.atomic_load::<u32>())
            else {
                return -14;
            };
            if word != expected {
                return -11;
            }
            table.entry(address).or_default().push_back(waker.clone());
        }

        self.deadlines.wait(&waiter, &waker, deadline);
        let mut table = self.futexes.lock();
        let Some(queue) = table.get_mut(&address) else {
            return 0;
        };
        if let Some(index) = queue
            .iter()
            .position(|registered| Arc::ptr_eq(registered, &waker))
        {
            queue.remove(index);
            if queue.is_empty() {
                table.remove(&address);
            }
            return -110;
        }
        0
    }

    fn wake(&self, address: usize, limit: usize) -> usize {
        let wakes = {
            let mut table = self.futexes.lock();
            let Some(queue) = table.get_mut(&address) else {
                return 0;
            };
            let count = limit.min(queue.len());
            let wakes: Vec<_> = queue.drain(..count).collect();
            if queue.is_empty() {
                table.remove(&address);
            }
            wakes
        };
        let count = wakes.len();
        for waker in wakes {
            waker.wake_up();
        }
        count
    }
}

fn execute(
    space: Arc<VmSpace>,
    threads: Arc<Threads>,
    context: UserContext,
    mut fs_base: FsBase,
    thread_id: u32,
    mut clear_child_tid: Option<usize>,
    mut signal_mask: u64,
) -> AppExitCode {
    let mut user = UserMode::new(context);
    let mut udp_writes = 0;
    #[cfg(any(feature = "redis", feature = "nginx"))]
    let mut mask = 0o022;
    let status = (|| {
        'dispatch: loop {
            let reason = user.execute(&Activate(&space, fs_base));
            cpu::UserCpu::after_user_run();
            if reason != ReturnReason::UserSyscall {
                ostd::early_println!("user task {} stopped with {:?}", thread_id, reason);
                return AppExitCode::Failure;
            }
            let parent_context =
                (user.context().general_regs().rax == 56).then(|| user.context().clone());
            let regs = user.context_mut().general_regs_mut();
            macro_rules! user_access {
                ($operation:expr) => {
                    match $operation {
                        Ok(value) => value,
                        Err(_) => {
                            regs.rax = (-14isize) as usize;
                            continue 'dispatch;
                        }
                    }
                };
            }
            #[cfg(feature = "sqlite")]
            if descriptor::handles_sqlite_syscall(regs.rax)
                && let Some(result) = threads.files.lock().sqlite_syscall(
                    &space,
                    regs.rax,
                    [regs.rdi, regs.rsi, regs.rdx, regs.r10],
                )
            {
                regs.rax = result as usize;
                continue;
            }
            match (regs.rax, regs.rdi) {
                #[cfg(any(feature = "redis", feature = "nginx"))]
                (95, new_mask) => regs.rax = core::mem::replace(&mut mask, new_mask & 0o777),
                #[cfg(any(feature = "redis", feature = "nginx"))]
                (79, address) => {
                    if regs.rsi < 2 {
                        regs.rax = (-34isize) as usize;
                    } else {
                        user_access!(
                            space
                                .writer(address, 2)
                                .and_then(|mut writer| writer.write_val(b"/\0"))
                        );
                        regs.rax = 2;
                    }
                }
                #[cfg(feature = "redis")]
                (4 | 6, _) => regs.rax = (-2isize) as usize,
                #[cfg(feature = "redis")]
                (8, _) => regs.rax = (-29isize) as usize,
                #[cfg(any(feature = "redis", feature = "nginx"))]
                (20, fd) if fd >= 3 => {
                    regs.rax = threads
                        .write_vectors(&space, fd as i32, regs.rsi, regs.rdx)
                        .unwrap_or_else(|errno| errno) as usize;
                }
                #[cfg(feature = "nginx")]
                (110, _) => regs.rax = 0,
                #[cfg(feature = "nginx")]
                (63, address) => {
                    let mut uts = [0u8; 65 * 6];
                    for (field, value) in uts.chunks_exact_mut(65).zip([
                        "Asterinas",
                        "libos",
                        "0.19",
                        "LibOS",
                        "x86_64",
                        "",
                    ]) {
                        field[..value.len()].copy_from_slice(value.as_bytes());
                    }
                    user_access!(
                        space
                            .writer(address, uts.len())
                            .and_then(|mut w| w.write_val(&uts))
                    );
                    regs.rax = 0;
                }
                #[cfg(feature = "nginx")]
                (16, fd) if regs.rsi == 0x5421 => {
                    let on = user_access!(
                        space
                            .reader(regs.rdx, 4)
                            .and_then(|mut r| r.read_val::<i32>())
                    );
                    regs.rax = threads.files.lock().flags(
                        fd as i32,
                        4,
                        if on != 0 { descriptor::NONBLOCK } else { 0 },
                    ) as usize;
                }
                (23, nfds) => {
                    regs.rax = select::wait(
                        &threads,
                        &space,
                        nfds,
                        [regs.rsi, regs.rdx, regs.r10],
                        regs.r8,
                    ) as usize;
                }
                (158, ARCH_SET_FS) if regs.rsi < MAX_USERSPACE_VADDR => {
                    fs_base = FsBase::new(regs.rsi);
                    regs.rax = 0;
                }
                (218, address) if space.writer(address, 4).is_ok() => {
                    clear_child_tid = Some(address);
                    regs.rax = thread_id as usize;
                }
                (12, requested) => {
                    let mut memory = threads.memory.lock();
                    if (memory.heap..=HEAP_END).contains(&requested)
                        && map_zeroed(
                            &space,
                            memory.heap.next_multiple_of(PAGE),
                            requested,
                            PageFlags::RW,
                        )
                        .is_ok()
                    {
                        memory.heap = requested;
                    }
                    regs.rax = memory.heap;
                }
                (9, requested)
                    if regs.rsi != 0
                        && regs.rsi <= 64 * 1024 * 1024
                        && regs.r8 == usize::MAX
                        && regs.r9 == 0
                        && regs.rdx & !3 == 0 =>
                {
                    let mut memory = threads.memory.lock();
                    let length = regs.rsi.next_multiple_of(PAGE);
                    let mut flags = PageFlags::empty();
                    flags.set(PageFlags::R, regs.rdx & 1 != 0);
                    flags.set(PageFlags::W, regs.rdx & 2 != 0);
                    if regs.r10 == 0x22 && requested == 0 {
                        regs.rax = memory
                            .map(&space, length, flags)
                            .unwrap_or((-12isize) as usize);
                    } else if regs.r10 == 0x32
                        && requested % PAGE == 0
                        && requested >= HEAP
                        && requested <= memory.heap
                        && length <= memory.heap - requested
                    {
                        // musl protects the break's guard page with an anonymous fixed PROT_NONE mapping.
                        if regs.rdx != 0 {
                            regs.rax = (-22isize) as usize;
                            continue;
                        }
                        unmap(&space, requested, requested + length);
                        regs.rax = requested;
                    } else {
                        regs.rax = (-22isize) as usize;
                    }
                }
                (9, 0)
                    if (1..=stream_file::MAX_LEN).contains(&regs.rsi)
                        && regs.r10 == 1
                        && regs.r9 == 0
                        && regs.rdx & !3 == 0 =>
                {
                    let result = (|| {
                        let file = threads.files.lock().stream_file(regs.r8 as i32)?;
                        let mut file = file.lock();
                        let mut flags = PageFlags::empty();
                        flags.set(PageFlags::R, regs.rdx & 1 != 0);
                        flags.set(PageFlags::W, regs.rdx & 2 != 0);
                        let address = threads
                            .memory
                            .lock()
                            .map_shared(&space, file.frames(regs.rsi)?, flags)
                            .map_err(|_| -12isize)?;
                        file.mark_mapped();
                        Ok::<usize, isize>(address)
                    })();
                    regs.rax = result.unwrap_or_else(|errno| errno as usize);
                }
                (13, signal)
                    if (1..=64).contains(&signal)
                        && signal != 9
                        && signal != 19
                        && regs.r10 == 8 =>
                {
                    let mut signal_actions = threads.signal_actions.lock();
                    let old_action = signal_actions[signal];
                    if regs.rsi != 0 {
                        let mut reader = user_access!(space.reader(regs.rsi, 32));
                        for cell in &mut signal_actions[signal] {
                            *cell = user_access!(reader.read_val::<u64>());
                        }
                    }
                    if regs.rdx != 0 {
                        let mut writer = user_access!(space.writer(regs.rdx, 32));
                        for cell in old_action {
                            user_access!(writer.write_val(&cell));
                        }
                    }
                    regs.rax = 0;
                }
                (14, how) if regs.r10 == 8 => {
                    let old_mask = signal_mask;
                    if regs.rsi != 0 {
                        let updated = user_access!(
                            space
                                .reader(regs.rsi, 8)
                                .and_then(|mut reader| reader.read_val::<u64>())
                        );
                        signal_mask = match how {
                            0 => old_mask | updated,
                            1 => old_mask & !updated,
                            2 => updated,
                            _ => return AppExitCode::Failure,
                        } & !((1 << 8) | (1 << 18));
                    }
                    if regs.rdx != 0 {
                        user_access!(
                            space
                                .writer(regs.rdx, 8)
                                .and_then(|mut writer| writer.write_val(&old_mask))
                        );
                    }
                    regs.rax = 0;
                }
                (10, address)
                    if address >= MMAP
                        && address % PAGE == 0
                        && regs.rdx == 3
                        && regs.rsi != 0
                        && regs.rsi % PAGE == 0
                        && address <= MMAP_END
                        && regs.rsi <= MMAP_END - address =>
                {
                    let end = address + regs.rsi;
                    let range = address..end;
                    let preempt = disable_preempt();
                    let mut cursor = user_access!(space.cursor_mut(&preempt, &range));
                    for page in (address..end).step_by(PAGE) {
                        user_access!(cursor.jump(page));
                        if user_access!(cursor.query()).1.is_none() {
                            regs.rax = (-12isize) as usize;
                            continue 'dispatch;
                        }
                    }
                    for page in (address..end).step_by(PAGE) {
                        user_access!(cursor.jump(page));
                        cursor.protect_next(PAGE, |flags, _| *flags = PageFlags::RW);
                    }
                    cursor
                        .flusher()
                        .issue_tlb_flush(TlbFlushOp::for_range(range));
                    cursor.flusher().dispatch_tlb_flush();
                    regs.rax = 0;
                }
                (56, CLONE_MEMCACHED_THREAD)
                    if regs.rsi < MAX_USERSPACE_VADDR && regs.r8 < MAX_USERSPACE_VADDR =>
                {
                    if threads
                        .live_workers
                        .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                            (count < WORKER_LIMIT).then_some(count + 1)
                        })
                        .is_err()
                    {
                        regs.rax = (-11isize) as usize;
                        continue;
                    }
                    let slot = WorkerSlot(threads.clone());
                    let tid = threads.next_id.fetch_add(1, Ordering::Relaxed) + 2;
                    let mut child_context = parent_context.unwrap();
                    child_context.set_stack_pointer(regs.rsi);
                    child_context.general_regs_mut().rax = 0;
                    let child_space = space.clone();
                    let child_threads = threads.clone();
                    let child_tls = FsBase::new(regs.r8);
                    let child_clear = regs.r10;
                    let task = TaskOptions::new(move || {
                        let _slot = slot;
                        let _ = execute(
                            child_space,
                            child_threads,
                            child_context,
                            child_tls,
                            tid,
                            Some(child_clear),
                            signal_mask,
                        );
                    })
                    .local_data(cpu::UserCpu::inherit())
                    .build();
                    let Ok(task) = task else {
                        regs.rax = (-11isize) as usize;
                        continue;
                    };
                    user_access!(
                        space
                            .writer(regs.rdx, 4)
                            .and_then(|mut writer| writer.write_val(&tid))
                    );
                    Arc::new(task).start();
                    regs.rax = tid as usize;
                }
                (56, _) => regs.rax = (-22isize) as usize,
                // musl realloc falls back to allocating and copying on mremap failure.
                #[cfg(any(feature = "graph-bfs", feature = "graph-bfs-http"))]
                (25, _) => regs.rax = (-38isize) as usize,
                (202, address) if regs.rsi & !128 == 0 && address % 4 == 0 => {
                    regs.rax =
                        threads.futex_wait(&space, address, regs.rdx as u32, regs.r10) as usize;
                }
                (202, address) if regs.rsi & !128 == 1 => {
                    regs.rax = threads.wake(address, regs.rdx);
                }
                (11, address)
                    if address >= MMAP
                        && address % PAGE == 0
                        && regs.rsi != 0
                        && address <= MMAP_END
                        && regs.rsi <= MMAP_END - address =>
                {
                    let length = regs.rsi.next_multiple_of(PAGE);
                    let mut memory = threads.memory.lock();
                    unmap(&space, address, address + length);
                    memory.release(address, address + length);
                    regs.rax = 0;
                }
                (2 | 87, path_addr) => {
                    let is_unlink = regs.rax == 87;
                    let mut reader = user_access!(space.reader(path_addr, 96));
                    let mut path = Vec::new();
                    while path.len() < 96 {
                        let byte = user_access!(reader.read_val::<u8>());
                        if byte == 0 {
                            break;
                        }
                        path.push(byte);
                    }
                    let path = core::str::from_utf8(&path).unwrap_or("");
                    let is_stream_file = path.strip_prefix("/tmp/iperf3.").is_some_and(|suffix| {
                        suffix.len() == 6 && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
                    });
                    if is_unlink {
                        regs.rax = if is_stream_file {
                            threads.files.lock().unlink_stream_file(path.as_bytes())
                        } else {
                            -2
                        } as usize;
                        continue;
                    }
                    // musl mkstemp uses O_RDWR | O_CREAT | O_EXCL and O_LARGEFILE.
                    const OPEN_TEMP: usize = 2 | 0o100 | 0o200;
                    const LARGEFILE: usize = 0o100000;
                    if is_stream_file && regs.rsi & !(LARGEFILE | descriptor::CLOEXEC) == OPEN_TEMP
                    {
                        regs.rax = threads
                            .files
                            .lock()
                            .create_stream_file(path.as_bytes(), regs.rsi)
                            as usize;
                        continue;
                    }
                    if path == "/dev/urandom"
                        && regs.rsi & !(LARGEFILE | descriptor::OPEN_FLAGS) == 0
                    {
                        regs.rax = threads.files.lock().open_random(regs.rsi) as usize;
                        continue;
                    }
                    // musl falls back to UTC without a local timezone file.
                    if cfg!(any(feature = "redis", feature = "nginx"))
                        || path == "/etc/localtime"
                        || (path.starts_with("/proc/self/task/") && path.ends_with("/comm"))
                    {
                        regs.rax = (-2isize) as usize;
                    } else {
                        ostd::early_println!("unsupported user-mode open path {}", path);
                        return AppExitCode::Failure;
                    }
                }
                (77, fd) => {
                    let file = threads.files.lock().stream_file(fd as i32);
                    let result = file.and_then(|file| {
                        if (regs.rsi as i64) < 0 {
                            return Err(-22);
                        }
                        file.lock().resize(regs.rsi)
                    });
                    regs.rax = result.map_or_else(|errno| errno as usize, |()| 0);
                }
                (41, 2) if regs.rsi & !descriptor::OPEN_FLAGS == 1 && matches!(regs.rdx, 0 | 6) => {
                    regs.rax = threads
                        .files
                        .lock()
                        .socket(regs.rsi & descriptor::OPEN_FLAGS)
                        as usize;
                }
                (41, 2)
                    if regs.rsi & !descriptor::OPEN_FLAGS == 2 && matches!(regs.rdx, 0 | 17) =>
                {
                    regs.rax = threads
                        .files
                        .lock()
                        .udp_socket(regs.rsi & descriptor::OPEN_FLAGS)
                        as usize;
                }
                (42, fd) => {
                    regs.rax = threads
                        .files
                        .lock()
                        .connect_datagram(fd as i32, &space, regs.rsi, regs.rdx)
                        as usize;
                }
                (49, fd) => {
                    regs.rax = threads
                        .files
                        .lock()
                        .bind(fd as i32, &space, regs.rsi, regs.rdx)
                        as usize;
                }
                (50, fd) => {
                    regs.rax = threads.files.lock().listen(fd as i32, regs.rsi) as usize;
                }
                (43 | 288, fd) => {
                    let flags = if regs.rax == 288 { regs.r10 } else { 0 };
                    regs.rax = threads
                        .files
                        .lock()
                        .accept(fd as i32, &space, regs.rsi, regs.rdx, flags)
                        as usize;
                }
                (51, fd) => {
                    regs.rax = threads
                        .files
                        .lock()
                        .local(fd as i32, &space, regs.rsi, regs.rdx)
                        as usize;
                }
                (52, fd) => {
                    regs.rax = threads
                        .files
                        .lock()
                        .peer(fd as i32, &space, regs.rsi, regs.rdx)
                        as usize;
                }
                (54, fd) => {
                    regs.rax = threads
                        .files
                        .lock()
                        .socket_option(fd as i32, regs.rsi, regs.rdx, &space, regs.r10, regs.r8)
                        as usize;
                }
                (45, fd) => {
                    let recv = |files: &mut descriptor::Files| {
                        files.recvfrom(
                            &space,
                            fd as i32,
                            regs.rsi,
                            regs.rdx,
                            regs.r10,
                            [regs.r8, regs.r9],
                        )
                    };
                    regs.rax = if regs.r10 & 0x40 != 0 {
                        recv(&mut threads.files.lock())
                    } else {
                        threads.socket_io(fd as i32, recv)
                    } as usize;
                }
                (55, fd) => {
                    regs.rax =
                        threads.files.lock().get_socket_option(
                            fd as i32, &space, regs.rsi, regs.rdx, regs.r10, regs.r8,
                        ) as usize;
                }
                (46, fd) if fd >= 3 => {
                    regs.rax = match threads.send_message(&space, fd as i32, regs.rsi) {
                        Ok(sent) => sent as usize,
                        Err(errno) => errno as usize,
                    };
                }
                (291, flags) if flags & !descriptor::CLOEXEC == 0 => {
                    regs.rax = threads.files.lock().epoll(flags) as usize;
                }
                (290, initial) if regs.rsi & !descriptor::OPEN_FLAGS == 0 => {
                    regs.rax = threads.files.lock().eventfd(initial as u32, regs.rsi) as usize;
                }
                (293, addr) if regs.rsi & !descriptor::OPEN_FLAGS == 0 => {
                    regs.rax = threads.files.lock().pipe(&space, addr, regs.rsi) as usize;
                }
                (233, epoll) => {
                    regs.rax = threads.files.lock().ctl(
                        epoll as i32,
                        regs.rsi,
                        regs.rdx as i32,
                        &space,
                        regs.r10,
                    ) as usize;
                    threads.changes.notify();
                }
                (232 | 281, epoll)
                    if regs.r8 == 0 && (1..=i32::MAX as usize / 12).contains(&regs.rdx) =>
                {
                    regs.rax = threads.wait_events(
                        &space,
                        epoll as i32,
                        regs.rsi,
                        regs.rdx,
                        regs.r10 as i32,
                    ) as usize;
                }
                (72, fd) => {
                    regs.rax = threads.files.lock().flags(fd as i32, regs.rsi, regs.rdx) as usize;
                }
                (3, fd) => {
                    regs.rax = threads.files.lock().close(fd as i32) as usize;
                    threads.changes.notify();
                }
                (32, fd @ (1 | 2)) => {
                    regs.rax = threads.files.lock().dup_console(fd) as usize;
                }
                #[cfg(feature = "worker-http")]
                (0, 0) => {
                    regs.rax = threads.worker.read(&space, regs.rsi, regs.rdx, true) as usize;
                }
                #[cfg(feature = "worker-http")]
                (19, 0) => {
                    regs.rax = worker_vectors(&space, regs.rsi, regs.rdx, |base, len, first| {
                        threads.worker.read(&space, base, len, first)
                    }) as usize;
                }
                #[cfg(not(feature = "worker-http"))]
                (0, 0) if APP_STDIN.is_some() => {
                    regs.rax = threads.files.lock().read(&space, 0, regs.rsi, regs.rdx) as usize;
                }
                (0, fd) if fd >= 3 => {
                    regs.rax = threads.socket_io(fd as i32, |files| {
                        files.read(&space, fd as i32, regs.rsi, regs.rdx)
                    }) as usize;
                    if (regs.rax as isize) > 0 {
                        threads.changes.notify();
                    }
                }
                (19, fd) if fd >= 3 || (fd == 0 && APP_STDIN.is_some()) => {
                    regs.rax = threads
                        .read_vectors(&space, fd as i32, regs.rsi, regs.rdx)
                        .unwrap_or_else(|errno| errno) as usize;
                }
                (1, fd) if fd >= 3 => {
                    let console_target = threads.files.lock().console_target(fd as i32);
                    if let Some(target) = console_target {
                        regs.rax = user_access!(output(&space, target, regs.rsi, regs.rdx));
                    } else {
                        regs.rax = threads.socket_io(fd as i32, |files| {
                            files.write(&space, fd as i32, regs.rsi, regs.rdx, &threads.changes)
                        }) as usize;
                        if (regs.rax as isize) > 0 && threads.files.lock().is_udp(fd as i32) {
                            udp_writes += 1;
                            if udp_writes == UDP_SEND_BUDGET {
                                udp_writes = 0;
                                // A busy UDP stream must leave time for the control connection.
                                ostd::task::Task::yield_now();
                            }
                        }
                    }
                }
                (35, address) => {
                    regs.rax = match read_duration(&space, address) {
                        Ok(duration) => {
                            match aster_libos::time::monotonic().checked_add(duration) {
                                Some(deadline) => {
                                    let (waiter, waker) = Waiter::new_pair();
                                    threads.deadlines.wait(&waiter, &waker, Some(deadline));
                                    0
                                }
                                None => (-22isize) as usize,
                            }
                        }
                        Err(errno) => errno as usize,
                    };
                }
                (228, clock @ (0 | 1 | 4 | 5 | 6 | 7)) => {
                    let instant = aster_libos::time::monotonic();
                    let epoch = if clock == 0 || clock == 5 {
                        REALTIME_EPOCH
                    } else {
                        0
                    };
                    let mut writer = user_access!(space.writer(regs.rsi, 16));
                    user_access!(writer.write_val(&(epoch + instant.as_secs())));
                    user_access!(writer.write_val(&u64::from(instant.subsec_nanos())));
                    regs.rax = 0;
                }
                (230, clock @ (0 | 1)) if regs.rsi <= 1 => {
                    let deadline = read_duration(&space, regs.rdx).and_then(|duration| {
                        if regs.rsi == 0 {
                            aster_libos::time::monotonic()
                                .checked_add(duration)
                                .ok_or(-22)
                        } else {
                            let epoch = if clock == 0 { REALTIME_EPOCH } else { 0 };
                            Ok(duration.saturating_sub(Duration::from_secs(epoch)))
                        }
                    });
                    regs.rax = match deadline {
                        Ok(deadline) => {
                            let (waiter, waker) = Waiter::new_pair();
                            threads.deadlines.wait(&waiter, &waker, Some(deadline));
                            0
                        }
                        Err(errno) => errno as usize,
                    };
                }
                (228, 2) => {
                    let [user, kernel] = cpu::UserCpu::process_cpu_micros();
                    let micros = user.saturating_add(kernel);
                    let mut writer = user_access!(space.writer(regs.rsi, 16));
                    user_access!(writer.write_val(&(micros / 1_000_000)));
                    user_access!(writer.write_val(&(micros % 1_000_000 * 1_000)));
                    regs.rax = 0;
                }
                (102 | 104 | 107 | 108, _) => regs.rax = 1000,
                (39, _) => regs.rax = 1,
                (98, 0) => {
                    let [user, kernel] = cpu::UserCpu::process_cpu_micros();
                    let mut usage = [0u64; 18];
                    usage[..4].copy_from_slice(&[
                        user / 1_000_000,
                        user % 1_000_000,
                        kernel / 1_000_000,
                        kernel % 1_000_000,
                    ]);
                    user_access!(
                        space
                            .writer(regs.rsi, size_of_val(&usage))
                            .and_then(|mut writer| writer.write_val(&usage))
                    );
                    regs.rax = 0;
                }
                (302, 0) if regs.rsi == 7 => {
                    let mut nofile = threads.nofile.lock();
                    let old = *nofile;
                    if regs.rdx != 0 {
                        let mut reader = user_access!(space.reader(regs.rdx, 16));
                        let current = user_access!(reader.read_val::<u64>());
                        let max = user_access!(reader.read_val::<u64>());
                        if current > max || max > old[1] {
                            regs.rax = (-1isize) as usize;
                            continue;
                        }
                        *nofile = [current, max];
                        threads.files.lock().set_limit(current as i32);
                    }
                    if regs.r10 != 0 {
                        let mut writer = user_access!(space.writer(regs.r10, 16));
                        user_access!(writer.write_val(&old[0]));
                        user_access!(writer.write_val(&old[1]));
                    }
                    regs.rax = 0;
                }
                (16, 1 | 2) if regs.rsi == 0x5413 => regs.rax = (-25isize) as usize,
                (1, fd @ (1 | 2)) => {
                    #[cfg(feature = "worker-http")]
                    if fd == 1 {
                        regs.rax = threads.worker.write(&space, regs.rsi, regs.rdx) as usize;
                        continue;
                    }
                    regs.rax = user_access!(output(&space, fd, regs.rsi, regs.rdx));
                }
                (20, fd @ (1 | 2))
                    if regs.rdx <= 16 || (fd == 1 && cfg!(feature = "worker-http")) =>
                {
                    #[cfg(feature = "worker-http")]
                    if fd == 1 {
                        regs.rax = worker_vectors(&space, regs.rsi, regs.rdx, |base, len, _| {
                            threads.worker.write(&space, base, len)
                        }) as usize;
                        continue;
                    }
                    let mut total = 0;
                    for index in 0..regs.rdx {
                        let mut iov =
                            user_access!(space.reader(
                                user_access!(regs.rsi.checked_add(index * 16).ok_or(())),
                                16
                            ));
                        let address = user_access!(iov.read_val::<usize>());
                        let length = user_access!(iov.read_val::<usize>());
                        total += user_access!(output(&space, fd, address, length));
                    }
                    regs.rax = total;
                }
                (60 | 231, status) => {
                    #[cfg(feature = "sqlite-ext2")]
                    if status == 0
                        && thread_id == 1
                        && let Err(error) = threads.files.lock().finish_sqlite()
                    {
                        ostd::early_println!("SQLite ext2 shutdown failed: {}", error);
                        return AppExitCode::Failure;
                    }
                    return if status == 0 {
                        AppExitCode::Success
                    } else {
                        AppExitCode::Failure
                    };
                }
                // Optional host queries and process controls are unavailable.
                #[cfg(feature = "redis")]
                (99 | 38 | 157, _) => regs.rax = (-38isize) as usize,
                #[cfg(feature = "nginx")]
                (204, _) => {
                    regs.rax = (-38isize) as usize;
                }
                _ => {
                    ostd::early_println!("unsupported syscall {} in task {}", regs.rax, thread_id);
                    return AppExitCode::Failure;
                }
            }
        }
    })();
    if let Some(address) = clear_child_tid {
        let _ = space
            .writer(address, 4)
            .and_then(|mut writer| writer.write_val(&0u32));
        threads.wake(address, 1);
    }
    status
}

#[ostd::main]
fn main() {
    aster_libos::boot(run);
}

fn read_iovecs(
    space: &VmSpace,
    address: usize,
    count: usize,
) -> Result<Vec<(usize, usize)>, isize> {
    if count > 1024 {
        return Err(-22);
    }
    let mut vectors = Vec::new();
    if count == 0 {
        return Ok(vectors);
    }
    let mut reader = space.reader(address, count * 16).map_err(|_| -14isize)?;
    vectors.try_reserve_exact(count).map_err(|_| -12isize)?;
    let mut total = 0usize;
    for _ in 0..count {
        let base = reader.read_val::<usize>().map_err(|_| -14isize)?;
        let len = reader.read_val::<usize>().map_err(|_| -14isize)?;
        total = total
            .checked_add(len)
            .filter(|n| *n <= isize::MAX as usize)
            .ok_or(-22isize)?;
        vectors.push((base, len));
    }
    Ok(vectors)
}

#[cfg(feature = "worker-http")]
fn worker_vectors(
    space: &VmSpace,
    address: usize,
    count: usize,
    mut transfer: impl FnMut(usize, usize, bool) -> isize,
) -> isize {
    let vectors = match read_iovecs(space, address, count) {
        Ok(vectors) => vectors,
        Err(error) => return error,
    };
    let mut total = 0;
    for (base, len) in vectors {
        if len == 0 {
            continue;
        }
        let transferred = transfer(base, len, total == 0);
        if transferred < 0 {
            return if total == 0 { transferred } else { total };
        }
        total += transferred;
        if transferred as usize != len {
            break;
        }
    }
    total
}

fn read_duration(space: &VmSpace, address: usize) -> Result<Duration, isize> {
    let mut reader = space.reader(address, 16).map_err(|_| -14isize)?;
    let seconds = reader.read_val::<i64>().map_err(|_| -14isize)?;
    let nanoseconds = reader.read_val::<i64>().map_err(|_| -14isize)?;
    if seconds < 0 || !(0..1_000_000_000).contains(&nanoseconds) {
        return Err(-22);
    }
    Ok(Duration::new(seconds as u64, nanoseconds as u32))
}

fn output(space: &VmSpace, _: usize, addr: usize, len: usize) -> ostd::Result<usize> {
    if len > 4096 {
        return Err(ostd::Error::InvalidArgs);
    }
    let mut bytes = alloc::vec![0; len];
    let mut reader = space.reader(addr, len)?;
    let mut writer = ostd::mm::VmWriter::from(bytes.as_mut_slice());
    reader
        .read_fallible(&mut writer)
        .map_err(|(error, _)| error)?;
    let text = core::str::from_utf8(&bytes).map_err(|_| ostd::Error::InvalidArgs)?;
    ostd::early_print!("{}", text);
    Ok(len)
}
