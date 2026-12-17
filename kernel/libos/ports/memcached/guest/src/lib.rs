// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

mod cpu;
mod deadlines;
mod descriptor;
#[cfg(feature = "dma-check")]
mod dma_check;
#[cfg(feature = "rollback-check")]
mod fault_check;
#[cfg(feature = "rollback-check")]
mod fault_check_pages;
#[cfg(feature = "graph-bfs-http")]
mod graph_http;
mod image;
#[cfg(feature = "multi-read-check")]
mod multi_read;
mod runtime;
#[cfg(all(feature = "clock", any(feature = "network", feature = "sqlite-common")))]
compile_error!("clock must be assembled without storage and network");
#[cfg(all(feature = "sqlite", feature = "sqlite-ext2"))]
compile_error!("select a single SQLite backend");
#[cfg(all(feature = "sqlite-common", not(any(feature = "sqlite", feature = "sqlite-ext2"))))]
compile_error!("sqlite-common requires a storage backend");
mod select;
mod signals;
#[cfg(feature = "smp-check")]
mod smp_check;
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

use aster_libos::{AppExitCode, readiness::ReadinessNotifier};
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

const PAGE: usize = 4096;
const HEAP: usize = 0x1000_0000;
const HEAP_END: usize = 0x1400_0000;
const MMAP: usize = 0x2000_0000;
const MMAP_END: usize = 0x3000_0000;
const STACK: usize = 0x7000_0000;
const ARCH_SET_FS: usize = 0x1002;
const CLONE_MEMCACHED_THREAD: usize = 0x7d0f00;
const WORKER_LIMIT: u32 = 32;
#[cfg(feature = "network")]
const UDP_SEND_BUDGET: usize = 32;
const REALTIME_EPOCH: u64 = 1_700_000_000;
#[cfg(all(feature = "ipc", any(feature = "network", feature = "sqlite-common", feature = "clock")))]
compile_error!("local IPC requires an image without network, storage or clock workload");
#[cfg(feature = "ipc")]
const APP_ARGS: &[&[u8]] = &[b"ipc\0"];
#[cfg(feature = "clock")]
const APP_ARGS: &[&[u8]] = &[b"clock\0"];
const IMAGE_SIZE: usize = include_bytes!("../memcached").len();

#[cfg(not(any(
    feature = "ipc",
    feature = "clock",
    feature = "graph-bfs",
    feature = "iperf3",
    feature = "sqlite-common",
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
#[cfg(feature = "iperf3")]
const APP_ARGS: &[&[u8]] = &[
    b"iperf3\0",
    b"-s\0",
    b"-B\0",
    b"10.0.2.15\0",
    b"--one-off\0",
    b"--forceflush\0",
];

#[cfg(feature = "sqlite-common")]
fn sqlite_args() -> &'static [&'static [u8]] {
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

fn map_page(
    space: &VmSpace,
    address: usize,
    page: &[u8],
    offset: usize,
    flags: PageFlags,
) -> Result<(), ()> {
    #[cfg(feature = "rollback-check")]
    if fault_check::reject_map() {
        return Err(());
    }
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

fn run() -> AppExitCode {
    #[cfg(feature = "rollback-check")]
    if !fault_check::boot(&IMAGE.0) {
        ostd::early_println!("ROLLBACK boot failed");
        return AppExitCode::Failure;
    }
    #[cfg(feature = "withdraw-check")]
    if !aster_libos::block::check_withdrawal() {
        ostd::early_println!("BIO withdrawal failed");
        return AppExitCode::Failure;
    }
    #[cfg(feature = "dma-check")]
    if dma_check::check().is_err() {
        ostd::early_println!("DMA check failed");
        return AppExitCode::Failure;
    }
    let space = Arc::new(VmSpace::new());
    let Ok(image_info) = image::load(&space, &IMAGE.0) else {
        ostd::early_println!("cannot map the embedded static ELF");
        return AppExitCode::Failure;
    };
    #[cfg(not(any(feature = "graph-bfs", feature = "sqlite-common")))]
    let args = APP_ARGS;
    #[cfg(feature = "sqlite-common")]
    let args = sqlite_args();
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
    let Ok(context) = runtime::context(&space, args, image_info) else {
        ostd::early_println!("guest stack rejected");
        return AppExitCode::Failure;
    };
    #[cfg(feature = "sqlite-ext2")]
    if let Err(error) = descriptor::check_storage() {
        ostd::early_println!("guest storage rejected: {}", error);
        return AppExitCode::Failure;
    }
    // One hook per boot, after all fallible image and storage preparation.
    ostd::mm::fault::inject_user_page_fault_handler(|_| Err(()));
    #[cfg(feature = "worker-http")]
    let worker = Arc::new(worker::Worker::new());
    let worker_failed = Arc::new(core::sync::atomic::AtomicBool::new(false));
    #[cfg(feature = "exit-read-check")]
    let orphan = Arc::new(Mutex::new(None));
    let threads = Arc::new(Threads {
        #[cfg(feature = "multi-read-check")]
        withdrawn: Mutex::new(None),
        #[cfg(feature = "exit-read-check")]
        orphan: orphan.clone(),
        worker_failed: worker_failed.clone(),
        group_exit: AtomicU32::new(0),
        next_id: AtomicU32::new(0),
        live_workers: AtomicU32::new(0),
        futexes: Mutex::new(BTreeMap::new()),
        memory: Mutex::new(Memory {
            heap: HEAP,
            free_mappings: BTreeMap::from([(MMAP, MMAP_END)]),
        }),
        signal_actions: Mutex::new([[0; 4]; 65]),
        nofile: Mutex::new([descriptor::FD_LIMIT as u64; 2]),
        files: descriptor::Files::new(APP_STDIN),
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
    #[cfg(not(feature = "worker-http"))]
    let observed = (Arc::downgrade(&space), Arc::downgrade(&threads));
    // Keep the volume alive until all user tasks relinquish their handles.
    #[cfg(feature = "sqlite-ext2")]
    let mut shutdown = Some(threads.clone());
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
    {
        let result = exit.1.wait_until(|| exit.0.lock().take());
        {
            // pthread_join may return as soon as clear_child_tid is stored.
            // Allow quiescing tasks to drop their last strong references.
            let deadlines = deadlines::Deadlines::new();
            loop {
                #[cfg(feature = "sqlite-ext2")]
                if observed.0.upgrade().is_none()
                    && let Some(owner) = shutdown.take()
                {
                    match Arc::try_unwrap(owner) {
                        Err(owner) => shutdown = Some(owner),
                        Ok(mut state) => {
                            // Unique ownership after try_unwrap permits lock-free final retirement.
                            if let Err(error) = state.files.finish_sqlite() {
                                ostd::early_println!("SQLite ext2 shutdown failed: {}", error);
                                return AppExitCode::Failure;
                            }
                            ostd::early_println!("EXT2 final owner finished");
                        }
                    }
                }
                if observed.0.upgrade().is_none() && observed.1.upgrade().is_none() {
                    ostd::early_println!("SMP released space=true threads=true");
                    #[cfg(feature = "exit-read-check")]
                    {
                        let receipt = orphan.lock().take();
                        let Some(read) = receipt.filter(|read| read.pending()) else {
                            ostd::early_println!("JOINT missing pending BIO");
                            return AppExitCode::Failure;
                        };
                        ostd::early_println!("JOINT detached pending=1 segment=live");
                        if !read.drain() {
                            ostd::early_println!("JOINT drain failed");
                            return AppExitCode::Failure;
                        }
                        ostd::early_println!("JOINT drained discarded=1 segment=released");
                        let mut page = [0u8; PAGE];
                        let Some(disk) = aster_libos::block::lookup_by_name("vda") else {
                            return AppExitCode::Failure;
                        };
                        if disk.read_bytes(9 * 1024 * 1024, &mut page).is_err()
                            || page.iter().any(|&byte| byte != 0x5a)
                        {
                            return AppExitCode::Failure;
                        }
                        ostd::early_println!("JOINT followup bytes=4096 verified");
                    }
                    if worker_failed.load(Ordering::Acquire) {
                        ostd::early_println!("SMP worker failure observed");
                        return AppExitCode::Failure;
                    }
                    return result;
                }
                let (waiter, waker) = Waiter::new_pair();
                let _keep_waker = waker;
                deadlines.wait(
                    &waiter,
                    &_keep_waker,
                    aster_libos::time::monotonic().checked_add(Duration::from_millis(1)),
                );
            }
        }
    }
    #[cfg(feature = "thumbnailer-http")]
    return thumbnail_http::serve(&worker);
    #[cfg(feature = "graph-bfs-http")]
    graph_http::serve(&worker)
}

struct Threads {
    #[cfg(feature = "multi-read-check")]
    withdrawn: Mutex<Option<multi_read::Pair>>,
    #[cfg(feature = "exit-read-check")]
    orphan: Arc<Mutex<Option<aster_libos::block::ExitRead>>>,
    worker_failed: Arc<core::sync::atomic::AtomicBool>,
    group_exit: AtomicU32,
    next_id: AtomicU32,
    live_workers: AtomicU32,
    futexes: Mutex<BTreeMap<usize, VecDeque<Arc<Waker>>>>,
    memory: Mutex<Memory>,
    signal_actions: Mutex<[[u64; 4]; 65]>,
    nofile: Mutex<[u64; 2]>,
    files: descriptor::Files,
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
        object: &Arc<descriptor::Object>,
        mut operation: impl FnMut(&descriptor::Object) -> isize,
    ) -> isize {
        let result = operation(object);
        if result != -11 {
            return result;
        }
        let Some(source) = object.blocking_io_source() else {
            return result;
        };

        let (waiter, waker) = Waiter::new_pair();
        loop {
            let _changes = self.changes.register(&waker);
            if self.group_exit.load(Ordering::Acquire) != 0 {
                return -4;
            }
            let _socket = source.register(&waker);
            if !self.files.attached(fd, object)
                || !object.blocking_io_source().is_some_and(|current| source.same_source(&current))
            {
                return -11;
            }
            let result = operation(object);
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
        let Some(poll) = self.files.pin(epoll) else {
            return -9;
        };
        let deadline = (timeout_ms >= 0)
            .then(|| aster_libos::time::monotonic() + Duration::from_millis(timeout_ms as u64));
        let (waiter, waker) = Waiter::new_pair();
        aster_event_wait::poll_until(
            &mut (),
            true,
            |_, _| {
                let changes = self.changes.register(&waker);
                if self.group_exit.load(Ordering::Acquire) != 0 {
                    return Err(-4);
                }
                let snapshot = self.files.interests(epoll, &poll)?;
                let sockets: Vec<_> = snapshot.iter()
                    .filter_map(|(_, o, _)| o.readiness_source())
                    .map(|source| source.register(&waker))
                    .collect();
                let ready = self.files.ready(epoll, &poll, &snapshot, space, address, limit);
                let expired = deadline.is_some_and(|d| aster_libos::time::monotonic() >= d);
                Ok((ready.or_else(|| expired.then_some(0)), (changes, sockets)))
            },
            |_| {
                self.deadlines.wait(&waiter, &waker, deadline);
                Ok(())
            },
        ).unwrap_or_else(|error| error)
    }

    #[cfg(feature = "network")]
    fn send_message(&self, space: &VmSpace, fd: i32, address: usize, flags: usize) -> Result<isize, isize> {
        let mut reader = space.reader(address, size_of::<[usize; 7]>()).map_err(|_| -14isize)?;
        let msg = aster_io_abi::Message::decode(reader.read_val().map_err(|_| -14isize)?);
        let file = self.files.pin(fd).ok_or(-9isize)?;
        if !file.is_tcp_stream() {
            return Err(-88);
        }
        if msg.name != 0 || msg.control_len != 0 {
            return Err(-95);
        }
        if msg.count > aster_io_abi::MAX_IOV {
            return Err(-90);
        }
        let vectors = read_iovecs(space, msg.iov, msg.count)?;
        let send = |socket: &descriptor::Object| {
            socket.write_vectors(space, &vectors, &self.changes).unwrap_or_else(|e| e)
        };
        // MSG_DONTWAIT is per call. Never change the shared open flags.
        Ok(if flags & 0x40 != 0 {
            send(&file)
        } else {
            self.socket_io(fd, &file, send)
        })
    }

    fn read_vectors(
        &self,
        space: &VmSpace,
        fd: i32,
        iov: usize,
        count: usize,
    ) -> Result<isize, isize> {
        let vectors = read_iovecs(space, iov, count)?;
        let file = self.files.pin(fd);
        let transferred = match file {
            Some(file) => self.socket_io(fd, &file, |object| {
                self.files.read_vectors(Some(object), fd, space, &vectors).unwrap_or_else(|e| e)
            }),
            None => self.files.read_vectors(None, fd, space, &vectors)?,
        };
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
            if self.group_exit.load(Ordering::Acquire) != 0 {
                return -4;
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
    #[cfg(feature = "clock")]
    ostd::early_println!("TASK begin {}", thread_id);
    cpu::UserCpu::bind(&space);
    #[cfg(feature = "smp-check")]
    smp_check::record(thread_id, "enter");
    #[cfg(feature = "exit-read-check")]
    let mut owned_read = None;
    #[cfg(feature = "multi-read-check")]
    let mut pair = None;
    let mut delivery = signals::Delivery::default();
    let mut user = UserMode::new(context);
    #[cfg(feature = "network")]
    let mut udp_writes = 0;
    let status = (|| {
        'dispatch: loop {
            match threads.group_exit.load(Ordering::Acquire) {
                1 => return AppExitCode::Success,
                2 => return AppExitCode::Failure,
                _ => {}
            }
            if delivery
                .deliver(
                    &threads,
                    &space,
                    user.context_mut(),
                    fs_base,
                    &mut signal_mask,
                )
                .is_err()
            {
                return AppExitCode::Failure;
            }
            let reason = runtime::next(&mut user, &space, fs_base);
            if reason != ReturnReason::UserSyscall {
                ostd::early_println!("user task {} stopped with {:?}", thread_id, reason);
                return AppExitCode::Failure;
            }
            if user.context().general_regs().rax == 15 {
                if delivery
                    .restore(user.context_mut(), &mut fs_base, &mut signal_mask)
                    .is_err()
                {
                    return AppExitCode::Failure;
                }
                continue;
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
            #[cfg(feature = "sqlite-common")]
            if matches!(regs.rax, 17 | 18) {
                let result = descriptor::positioned_sqlite(
                    regs.rax == 18,
                    &threads.files,
                    &space,
                    regs.rdi as i32,
                    regs.rsi,
                    regs.rdx,
                    regs.r10 as i64,
                );
                regs.rax = result.unwrap_or_else(|error| error as usize);
                continue;
            }
            #[cfg(feature = "sqlite-common")]
            if descriptor::handles_sqlite_syscall(regs.rax)
                && let Some(result) = threads.files.sqlite_syscall(
                    &space,
                    regs.rax,
                    [regs.rdi, regs.rsi, regs.rdx, regs.r10],
                )
            {
                regs.rax = result as usize;
                continue;
            }
            // clockid_t is a signed 32-bit ABI argument for every clock.
            let arg0 = if regs.rax == 228 {
                regs.rdi as u32 as usize
            } else {
                regs.rdi
            };
            match (regs.rax, arg0) {
                #[cfg(feature = "rollback-check")]
                (0x7f03, op @ (0 | 2)) => {
                    fault_check::arm_task(op == 2);
                    regs.rax = 0;
                }
                #[cfg(feature = "rollback-check")]
                (0x7f03, 1) => {
                    regs.rax = threads.live_workers.load(Ordering::Acquire) as usize;
                }
                #[cfg(feature = "multi-read-check")]
                (0x7f02, op) => {
                    let Some(value) = multi_read::step(&threads, thread_id, op, &mut pair) else {
                        ostd::early_println!("MULTI rejected tid={} op={}", thread_id, op);
                        return AppExitCode::Failure;
                    };
                    regs.rax = value;
                }
                // Private acceptance operation, not a Linux ABI extension.
                #[cfg(feature = "exit-read-check")]
                (0x7f01, 0) if thread_id == 2 && owned_read.is_none() => {
                    let owner = Arc::new(());
                    let Some(read) = aster_libos::block::lookup_by_name("vda")
                        .and_then(|d| aster_libos::block::ExitRead::submit(d.as_ref(), &owner))
                    else {
                        return AppExitCode::Failure;
                    };
                    while !read.published() {
                        ostd::task::Task::yield_now();
                    }
                    if !read.pending() {
                        return AppExitCode::Failure;
                    }
                    owned_read = Some((owner, read));
                    ostd::early_println!("JOINT published tid=2 segment=live");
                    regs.rax = 0;
                }
                (24, _) => {
                    ostd::task::Task::yield_now();
                    regs.rax = 0;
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
                        let file = threads.files.stream_file(regs.r8 as i32)?;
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
                    let updated = if regs.rsi != 0 {
                        let mut reader = user_access!(space.reader(regs.rsi, 32));
                        Some(user_access!(reader.read_val::<[u64; 4]>()))
                    } else {
                        None
                    };
                    let old_action = {
                        let mut actions = threads.signal_actions.lock();
                        let old = actions[signal];
                        if let Some(action) = updated {
                            actions[signal] = action;
                        }
                        old
                    };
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
                    .local_data(cpu::UserCpu::inherit());
                    #[cfg(feature = "smp-check")]
                    let task = smp_check::place(task, tid);
                    #[cfg(feature = "rollback-check")]
                    if fault_check::reject_task(false) {
                        drop(task);
                        regs.rax = (-11isize) as usize;
                        continue;
                    }
                    let task = task.build();
                    let Ok(task) = task else {
                        regs.rax = (-11isize) as usize;
                        continue;
                    };
                    #[cfg(feature = "rollback-check")]
                    if fault_check::reject_task(true) {
                        drop(task);
                        regs.rax = (-11isize) as usize;
                        continue;
                    }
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
                            threads.files.unlink_stream_file(path.as_bytes())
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
                            .create_stream_file(path.as_bytes(), regs.rsi)
                            as usize;
                        continue;
                    }
                    if path == "/dev/urandom"
                        && regs.rsi & !(LARGEFILE | descriptor::OPEN_FLAGS) == 0
                    {
                        regs.rax = threads.files.open_random(regs.rsi) as usize;
                        continue;
                    }
                    // musl falls back to UTC without a local timezone file.
                    if path == "/etc/localtime"
                        || (path.starts_with("/proc/self/task/") && path.ends_with("/comm"))
                    {
                        regs.rax = (-2isize) as usize;
                    } else {
                        ostd::early_println!("unsupported user-mode open path {}", path);
                        return AppExitCode::Failure;
                    }
                }
                (77, fd) => {
                    let file = threads.files.stream_file(fd as i32);
                    let result = file.and_then(|file| {
                        if (regs.rsi as i64) < 0 {
                            return Err(-22);
                        }
                        file.lock().resize(regs.rsi)
                    });
                    regs.rax = result.map_or_else(|errno| errno as usize, |()| 0);
                }
                #[cfg(feature = "network")]
                (41, family) => {
                    let (kind, flags) = aster_io_abi::socket_type(regs.rsi as i32);
                    let flags = flags as usize;
                    regs.rax = if family != 2 {
                        -97
                    } else if flags & !descriptor::OPEN_FLAGS != 0 {
                        -22
                    } else {
                        match (kind, regs.rdx) {
                            (1, 0 | 6) => threads.files.socket(flags),
                            (2, 0 | 17) => threads.files.udp_socket(flags),
                            _ => -93,
                        }
                    } as usize;
                }
                #[cfg(feature = "network")]
                (42, fd) => {
                    regs.rax = threads
                        .files
                        .connect_datagram(fd as i32, &space, regs.rsi, regs.rdx)
                        as usize;
                }
                #[cfg(feature = "network")]
                (49, fd) => {
                    regs.rax = threads
                        .files
                        .bind(fd as i32, &space, regs.rsi, regs.rdx)
                        as usize;
                }
                #[cfg(feature = "network")]
                (50, fd) => {
                    regs.rax = threads.files.listen(fd as i32, regs.rsi) as usize;
                }
                #[cfg(feature = "network")]
                (43 | 288, fd) => {
                    let flags = if regs.rax == 288 { regs.r10 } else { 0 };
                    regs.rax = threads
                        .files
                        .accept(fd as i32, &space, regs.rsi, regs.rdx, flags)
                        as usize;
                }
                #[cfg(feature = "network")]
                (51, fd) => {
                    regs.rax = threads
                        .files
                        .local(fd as i32, &space, regs.rsi, regs.rdx)
                        as usize;
                }
                #[cfg(feature = "network")]
                (52, fd) => {
                    regs.rax = threads
                        .files
                        .peer(fd as i32, &space, regs.rsi, regs.rdx)
                        as usize;
                }
                #[cfg(feature = "network")]
                (54, fd) => {
                    regs.rax = threads
                        .files
                        .socket_option(fd as i32, regs.rsi, regs.rdx, &space, regs.r10, regs.r8)
                        as usize;
                }
                #[cfg(feature = "network")]
                (45, fd) => {
                    let Some(object) = threads.files.pin(fd as i32) else {
                        regs.rax = -9isize as usize;
                        continue;
                    };
                    let recv = |object: &descriptor::Object| {
                        object.recvfrom(
                            &space,
                            regs.rsi,
                            regs.rdx,
                            regs.r10,
                            [regs.r8, regs.r9],
                        )
                    };
                    regs.rax = if regs.r10 & 0x40 != 0 {
                        recv(&object)
                    } else {
                        threads.socket_io(fd as i32, &object, recv)
                    } as usize;
                }
                #[cfg(feature = "network")]
                (55, fd) => {
                    regs.rax =
                        threads.files.get_socket_option(
                            fd as i32, &space, regs.rsi, regs.rdx, regs.r10, regs.r8,
                        ) as usize;
                }
                #[cfg(feature = "network")]
                (46, _) if regs.rdx & !(0x40 | 0x4000) != 0 => {
                    regs.rax = -95isize as usize;
                }
                #[cfg(feature = "network")]
                (46, fd) => {
                    regs.rax = match threads.send_message(&space, fd as i32, regs.rsi, regs.rdx) {
                        Ok(sent) => sent as usize,
                        Err(errno) => errno as usize,
                    };
                }
                (291, flags) if flags & !descriptor::CLOEXEC == 0 => {
                    regs.rax = threads.files.epoll(flags) as usize;
                }
                (290, initial) if regs.rsi & !descriptor::OPEN_FLAGS == 0 => {
                    regs.rax = threads.files.eventfd(initial as u32, regs.rsi) as usize;
                }
                (293, addr) if regs.rsi & !descriptor::OPEN_FLAGS == 0 => {
                    regs.rax = threads.files.pipe(&space, addr, regs.rsi) as usize;
                }
                (233, epoll) => {
                    regs.rax = threads.files.ctl(
                        epoll as i32,
                        regs.rsi,
                        regs.rdx as i32,
                        &space,
                        regs.r10,
                    ) as usize;
                    threads.changes.notify();
                }
                (232 | 281, epoll)
                    if (regs.rax == 232 || regs.r8 == 0) && (1..=i32::MAX as usize / 12).contains(&regs.rdx) =>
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
                    regs.rax = threads.files.pin(fd as i32).map_or(-9, |o| o.flags(regs.rsi, regs.rdx)) as usize;
                }
                (3, fd) => {
                    regs.rax = threads.files.close(fd as i32) as usize;
                    threads.changes.notify();
                }
                #[cfg(feature = "sqlite-common")]
                (32, fd) if fd as i32 != 1 && fd as i32 != 2 => {
                    regs.rax = threads.files.dup_sqlite(fd as i32) as usize;
                }
                (32, fd @ (1 | 2)) => {
                    regs.rax = threads.files.dup_console(fd) as usize;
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
                    regs.rax = threads.files.read_stdin(&space, regs.rsi, regs.rdx) as usize;
                }
                (0, fd) if fd >= 3 => {
                    let Some(object) = threads.files.pin(fd as i32) else {
                        regs.rax = -9isize as usize;
                        continue;
                    };
                    #[cfg(feature = "sqlite-common")]
                    if let Some(result) = descriptor::sequential_sqlite(
                        &threads.files,
                        fd as i32,
                        &object,
                        false,
                        &space,
                        regs.rsi,
                        regs.rdx,
                    ) {
                        regs.rax = result.unwrap_or_else(|error| error as usize);
                        continue;
                    }
                    regs.rax = threads.socket_io(fd as i32, &object, |files| {
                        files.read(&space, regs.rsi, regs.rdx)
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
                (20, fd) if fd >= 3 => {
                    let Some(file) = threads.files.pin(fd as i32) else {
                        regs.rax = -9isize as usize;
                        continue;
                    };
                    regs.rax = read_iovecs(&space, regs.rsi, regs.rdx)
                        .map(|v| threads.socket_io(fd as i32, &file, |object| {
                            object.write_vectors(&space, &v, &threads.changes).unwrap_or_else(|e| e)
                        }))
                        .unwrap_or_else(|error| error) as usize;
                }
                (1, fd) if fd >= 3 => {
                    let Some(object) = threads.files.pin(fd as i32) else {
                        regs.rax = -9isize as usize;
                        continue;
                    };
                    #[cfg(feature = "sqlite-common")]
                    if let Some(result) = descriptor::sequential_sqlite(
                        &threads.files,
                        fd as i32,
                        &object,
                        true,
                        &space,
                        regs.rsi,
                        regs.rdx,
                    ) {
                        regs.rax = result.unwrap_or_else(|error| error as usize);
                        continue;
                    }
                    let console_target = object.console_target();
                    if let Some(target) = console_target {
                        regs.rax = user_access!(output(&space, target, regs.rsi, regs.rdx));
                    } else {
                        regs.rax = threads.socket_io(fd as i32, &object, |files| {
                            files.write(&space, regs.rsi, regs.rdx, &threads.changes)
                        }) as usize;
                        #[cfg(feature = "network")]
                        if (regs.rax as isize) > 0 && object.is_udp() {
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
                                    {
                                        let _changes = threads.changes.register(&waker);
                                        if threads.group_exit.load(Ordering::Acquire) == 0 {
                                            threads.deadlines.wait(&waiter, &waker, Some(deadline));
                                        }
                                    }
                                    0
                                }
                                None => (-22isize) as usize,
                            }
                        }
                        Err(errno) => errno as usize,
                    };
                }
                (228, id) if id as i32 == aster_linux_ops::MONOTONIC => {
                    let result = aster_linux_ops::clock_gettime_monotonic(
                        aster_libos::time::monotonic,
                        |value| {
                            let mut out = space.writer(regs.rsi, 16).map_err(|_| -14isize)?;
                            out.write_val(&value).map_err(|_| -14isize)
                        },
                        || -75isize,
                    );
                    regs.rax = result.map_or_else(|error| error as usize, |_| 0);
                }
                (228, clock @ (0 | 4 | 5 | 6 | 7)) => {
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
                            {
                                let _changes = threads.changes.register(&waker);
                                if threads.group_exit.load(Ordering::Acquire) == 0 {
                                    threads.deadlines.wait(&waiter, &waker, Some(deadline));
                                }
                            }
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
                (228, _) => regs.rax = (-22isize) as usize,
                (102 | 104 | 107 | 108, _) => regs.rax = 1000,
                (186, _) => regs.rax = thread_id as usize,
                (200, tid) => {
                    regs.rax =
                        delivery.send(&threads, thread_id, tid as u32, regs.rsi as i32) as usize
                }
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
                        threads.files.set_limit(current as i32);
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
                    if regs.rax == 231 {
                        let _ = threads.group_exit.compare_exchange(
                            0,
                            if status == 0 { 1 } else { 2 },
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        );
                        let table = threads.futexes.lock();
                        for queue in table.values() {
                            for waker in queue {
                                waker.wake_up();
                            }
                        }
                        threads.changes.notify();
                    }
                    return if status == 0 {
                        AppExitCode::Success
                    } else {
                        AppExitCode::Failure
                    };
                }
                _ => {
                    ostd::early_println!("unsupported syscall {} in task {}", regs.rax, thread_id);
                    return AppExitCode::Failure;
                }
            }
        }
    })();
    #[cfg(feature = "exit-read-check")]
    if let Some((owner, read)) = owned_read {
        let pending = read.pending();
        drop(owner);
        *threads.orphan.lock() = Some(read);
        if pending {
            ostd::early_println!("JOINT exit tid=2 pending=1 owner=dropped");
        }
    }
    #[cfg(feature = "multi-read-check")]
    if thread_id == 2
        && let Some(reads) = pair
    {
        let receipts = reads.withdraw();
        if receipts.pending() {
            *threads.withdrawn.lock() = Some(receipts);
            ostd::early_println!("MULTI withdrawn tid=2 pending=2 segments=live");
        }
    }
    // A joiner may run immediately after the clear. Publish failure first.
    // The observer holds only the flag, never a strong reference to Threads.
    if thread_id != 1 && matches!(status, AppExitCode::Failure) {
        threads.worker_failed.store(true, Ordering::Release);
    }
    if let Some(address) = clear_child_tid {
        let _ = space
            .writer(address, 4)
            .and_then(|mut writer| writer.write_val(&0u32));
        threads.wake(address, 1);
    }
    // The current CPU pins the last activated VmSpace. In the single-CPU
    // guest, detach a quiescent application before reporting its exit.
    // Keep the old Arc alive until after the IRQ-disabled switch. A live
    // worker may still need its current mappings for a fallible user copy.
    cpu::UserCpu::unbind();
    #[cfg(feature = "smp-check")]
    smp_check::record(thread_id, "leave");
    {
        let empty = Arc::new(VmSpace::new());
        empty.activate(&ostd::irq::disable_local());
    }
    #[cfg(feature = "clock")]
    ostd::early_println!("TASK end {}", thread_id);
    status
}

#[ostd::main]
fn main() {
    #[cfg(feature = "smp-check")]
    smp_check::install();
    aster_libos::boot(run);
}

fn read_iovecs(
    space: &VmSpace,
    address: usize,
    count: usize,
) -> Result<Vec<(usize, usize)>, isize> {
    if count > aster_io_abi::MAX_IOV {
        return Err(-22);
    }
    let mut vectors = Vec::new();
    if count == 0 {
        return Ok(vectors);
    }
    let mut reader = space.reader(address, count * 16).map_err(|_| -14isize)?;
    vectors.try_reserve_exact(count).map_err(|_| -12isize)?;
    let mut left = aster_io_abi::MAX_BYTES;
    for _ in 0..count {
        let base = reader.read_val::<usize>().map_err(|_| -14isize)?;
        let len = reader.read_val::<usize>().map_err(|_| -14isize)?;
        if aster_io_abi::take_length(&mut left, len) != len {
            return Err(-22);
        }
        vectors.push((base, len));
    }
    Ok(vectors)
}

#[cfg(feature = "worker-http")]
fn worker_vectors(
    space: &VmSpace,
    address: usize,
    count: usize,
    transfer: impl FnMut(usize, usize, bool) -> isize,
) -> isize {
    let vectors = match read_iovecs(space, address, count) {
        Ok(vectors) => vectors,
        Err(error) => return error,
    };
    aster_io_abi::vectors(vectors, transfer).unwrap_or_else(|error| error)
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
