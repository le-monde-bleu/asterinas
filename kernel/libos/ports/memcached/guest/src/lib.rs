// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

mod cpu;
mod deadlines;
mod descriptor;
#[cfg(feature = "nginx")]
mod nginx_assets;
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
#[cfg(all(feature = "clock", any(feature = "network", feature = "file-service")))]
compile_error!("clock must be assembled without storage and network");
#[cfg(all(feature = "ram-file", feature = "disk-file"))]
compile_error!("select a single SQLite backend");
#[cfg(all(feature = "file-service", not(any(feature = "ram-file", feature = "disk-file"))))]
compile_error!("file-service requires a storage backend");
#[cfg(any(
    all(feature = "redis", feature = "file-service"),
    all(feature = "redis-rdb", feature = "redis-aof"),
    all(feature = "redis-runtime", not(any(feature = "redis", feature = "redis-rdb", feature = "redis-aof"))),
    all(feature = "redis-runtime", any(feature = "nginx", feature = "sqlite-ext2")),
    all(feature = "nginx", feature = "sqlite-speedtest"),
    all(feature = "sqlite-speedtest", feature = "network"),
))]
compile_error!("select one native service per image");
// graph-bfs constructs argv at runtime. Never let that shadow another
// service, or allow diagnostic hooks to change a production service.
#[cfg(any(
    all(feature = "graph-bfs", any(
        feature = "worker-http", feature = "thumbnailer", feature = "file-service",
        feature = "redis-runtime", feature = "iperf3", feature = "clock", feature = "ipc",
    )),
    all(feature = "file-service", any(
        feature = "worker-http", feature = "thumbnailer", feature = "iperf3",
    )),
    all(feature = "smp-check", any(feature = "nginx", feature = "sqlite-speedtest")),
    all(feature = "rollback-check", any(feature = "exit-read-check", feature = "multi-read-check")),
    all(feature = "exit-read-check", feature = "multi-read-check"),
    all(feature = "withdraw-check", feature = "ext2-recovery-check"),
))]
compile_error!("incompatible guest entry points or lifecycle checks");
mod select;
mod memory;
mod signals;
#[cfg(feature = "smp-check")]
mod smp_check;
mod stream_file;
mod task;
#[cfg(feature = "thumbnailer-http")]
mod thumbnail_http;
#[cfg(feature = "worker-http")]
mod transport;
#[cfg(feature = "worker-http")]
mod worker;

use memory::Memory;
use alloc::{
    collections::BTreeMap,
    sync::Arc,
    vec::Vec,
};
use core::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use aster_task_abi::sync as rules;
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
const WORKER_LIMIT: u32 = 32;
#[cfg(feature = "network")]
const UDP_SEND_BUDGET: usize = 32;
const REALTIME_EPOCH: u64 = 1_700_000_000;
#[cfg(all(feature = "ipc", any(feature = "network", feature = "file-service", feature = "clock")))]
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
    feature = "redis-runtime",
    feature = "iperf3",
    feature = "file-service",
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
#[cfg(feature = "redis-runtime")]
const APP_ARGS: &[&[u8]] = &[
    b"redis-server\0",
    b"--bind\0",
    b"10.0.2.15\0",
    // Test-only guest network. The runner binds the forwarded port to loopback.
    b"--protected-mode\0",
    b"no\0",
    b"--save\0",
    b"\0",
    b"--appendonly\0",
    #[cfg(not(feature = "redis-aof"))]
    b"no\0",
    #[cfg(feature = "redis-aof")]
    b"yes\0",
    #[cfg(all(feature = "redis-aof", not(feature = "redis-aof-default")))]
    b"--appenddirname\0",
    #[cfg(all(feature = "redis-aof", not(feature = "redis-aof-default")))]
    b".\0",
    #[cfg(feature = "redis-aof")]
    b"--appendfsync\0",
    #[cfg(feature = "redis-aof")]
    b"always\0",
    #[cfg(feature = "redis-aof")]
    b"--auto-aof-rewrite-percentage\0",
    #[cfg(feature = "redis-aof")]
    b"0\0",
    #[cfg(feature = "redis-rdb")]
    b"--dbfilename\0",
    #[cfg(feature = "redis-rdb")]
    b"snap.rdb\0",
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

#[cfg(all(feature = "file-service", not(any(feature = "nginx", feature = "redis-runtime"))))]
fn sqlite_args() -> &'static [&'static [u8]] {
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
    #[cfg(any(feature = "redis-runtime", not(any(feature = "graph-bfs", feature = "file-service"))))]
    let args = APP_ARGS;
    #[cfg(all(feature = "file-service", not(any(feature = "nginx", feature = "redis-runtime"))))]
    let args = sqlite_args();
    #[cfg(feature = "nginx")]
    let args: &[&[u8]] = &[b"nginx\0", b"-c\0", b"/volume/nginx.conf\0"];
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
    #[cfg(feature = "disk-file")]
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
    let files = descriptor::Files::new(APP_STDIN);
    #[cfg(feature = "object-read")]
    if files.prepare_fixture().is_err() {
        return AppExitCode::Failure;
    }
    #[cfg(feature = "nginx")]
    if nginx_assets::prepare(&files).is_err() {
        ostd::early_println!("NGINX RAMFS initialization failed");
        return AppExitCode::Failure;
    }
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
        memory: Mutex::new(Memory::new()),
        signals: Mutex::new(signals::State::new()),
        nofile: Mutex::new([descriptor::FD_LIMIT as u64; 2]),
        files,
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
    #[cfg(feature = "disk-file")]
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
                #[cfg(feature = "disk-file")]
                if observed.0.upgrade().is_none()
                    && let Some(owner) = shutdown.take()
                {
                    match Arc::try_unwrap(owner) {
                        Err(owner) => shutdown = Some(owner),
                        Ok(mut state) => {
                            // Unique ownership after try_unwrap permits lock-free final retirement.
                            if let Err(error) = state.files.finish_vfs() {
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
    futexes: Mutex<BTreeMap<rules::LocalKey, Vec<Arc<Waker>>>>,
    memory: Mutex<Memory>,
    signals: Mutex<signals::State>,
    nofile: Mutex<[u64; 2]>,
    files: descriptor::Files,
    changes: ReadinessNotifier,
    deadlines: deadlines::Deadlines,
    #[cfg(feature = "worker-http")]
    worker: Arc<worker::Worker>,
}

struct WorkerSlot(Arc<Threads>);

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        self.0.live_workers.fetch_sub(1, Ordering::Release);
    }
}

impl Threads {
    fn socket_io(
        &self,
        target: signals::Target,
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
            if self.group_exit.load(Ordering::Acquire) != 0 || self.signals.lock().interrupted(target) {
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

    #[cfg(feature = "epoll")]
    fn wait_events(
        &self,
        target: signals::Target,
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
                if self.group_exit.load(Ordering::Acquire) != 0 || self.signals.lock().interrupted(target) {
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
    fn send_message(&self, target: signals::Target, space: &VmSpace, fd: i32, address: usize, flags: usize) -> Result<isize, isize> {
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
            self.socket_io(target, fd, &file, send)
        })
    }

    fn read_vectors(
        &self,
        target: signals::Target,
        space: &VmSpace,
        fd: i32,
        iov: usize,
        count: usize,
    ) -> Result<isize, isize> {
        let vectors = read_iovecs(space, iov, count)?;
        let file = self.files.pin(fd);
        let transferred = match &file {
            Some(file) => self.socket_io(target, fd, &file, |object| {
                self.files.read_vectors(Some(object), fd, space, &vectors).unwrap_or_else(|e| e)
            }),
            None => self.files.read_vectors(None, fd, space, &vectors)?,
        };
        // A faulting counter copy may already have made the object writable.
        if transferred > 0 || (transferred == -14 && file.as_ref().is_some_and(|obj| obj.is_counter())) {
            self.changes.notify();
        }
        Ok(transferred)
    }

    fn sleep(&self, target: signals::Target, deadline: Duration, space: &VmSpace, rem: usize) -> usize {
        let (waiter, waker) = Waiter::new_pair();
        loop {
            let _changes = self.changes.register(&waker);
            let left = deadline.saturating_sub(aster_libos::time::monotonic());
            if left.is_zero() { return 0; }
            if self.group_exit.load(Ordering::Acquire) != 0 || self.signals.lock().interrupted(target) {
                if rem != 0 && space.writer(rem, 16).and_then(|mut w| {
                    w.write_val(&[left.as_secs(), u64::from(left.subsec_nanos())])
                }).is_err() { return (-14isize) as usize; }
                return (-4isize) as usize;
            }
            self.deadlines.wait(&waiter, &waker, Some(deadline));
        }
    }

    fn futex_wait(&self, target: signals::Target, space: &VmSpace, key: rules::LocalKey, expected: u32, timeout: usize) -> isize {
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
                .reader(key.address, 4)
                .and_then(|reader| reader.atomic_load::<u32>())
            else {
                return -14;
            };
            if self.group_exit.load(Ordering::Acquire) != 0 {
                return -4;
            }
            let queue = table.entry(key).or_default();
            if !rules::register(queue, word, expected, waker.clone()) {
                if queue.is_empty() { table.remove(&key); }
                return -11;
            }
        }

        if self.signals.lock().arm(target, &waker) {
            self.deadlines.wait(&waiter, &waker, deadline);
        }
        let interrupted = self.signals.lock().disarm(target);
        let mut table = self.futexes.lock();
        let Some(queue) = table.get_mut(&key) else { return 0 };
        if rules::cancel(queue, |item| Arc::ptr_eq(item, &waker)).is_none() {
            return 0;
        }
        if queue.is_empty() { table.remove(&key); }
        if interrupted || deadline.is_none_or(|d| aster_libos::time::monotonic() < d) {
            -4
        } else {
            -110
        }
    }

    fn wake(&self, key: rules::LocalKey, limit: usize) -> usize {
        let wakes = {
            let mut table = self.futexes.lock();
            let Some(queue) = table.get_mut(&key) else {
                return 0;
            };
            let mut wakes = Vec::new();
            rules::wake(queue, limit, |w| {
                wakes.push(w.clone());
                true
            });
            if queue.is_empty() {
                table.remove(&key);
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
    // Acceptance only. The upstream single-process loop exits immediately
    // on QUIT, so first withdraw admission and wait for the active peer.
    #[cfg(feature = "nginx-quit-check")]
    let mut draining = false;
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
                    thread_id,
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
            let target = delivery.target(thread_id, signal_mask);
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
            #[cfg(feature = "disk-file")]
            if matches!(regs.rax, 19 | 20)
                && let Some(object) = threads.files.pin(regs.rdi as i32)
                && object.is_regular_or_directory()
            {
                regs.rax = read_iovecs(&space, regs.rsi, regs.rdx)
                    .and_then(|vectors| descriptor::vectors_vfs(
                        &threads.files, regs.rdi as i32, &object, &space, regs.rax == 20, &vectors,
                    )).unwrap_or_else(|e| e) as usize;
                continue;
            }
            #[cfg(feature = "file-service")]
            if matches!(regs.rax, 17 | 18) {
                let result = descriptor::positioned_vfs(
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
            #[cfg(feature = "file-service")]
            if descriptor::handles_vfs_syscall(regs.rax)
                && let Some(result) = threads.files.vfs_syscall(
                    &space,
                    &threads.memory,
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
                (0x7f04, which @ 6..=9) => {
                    regs.rax = threads.files.file_gauge(which);
                }
                #[cfg(feature = "rollback-check")]
                (0x7f04, 5) => {
                    fault_check::arm_writeback();
                    regs.rax = 0;
                }
                #[cfg(feature = "rollback-check")]
                (0x7f04, after @ 0..=4) => {
                    fault_check::arm_map(after);
                    regs.rax = 0;
                }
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
                (0x7f01, mode @ (0 | 1)) if thread_id == 2 && owned_read.is_none() => {
                    let held = if mode == 1 {
                        let fd = regs.rsi as i32;
                        let Some(object) = threads.files.pin(fd) else {
                            return AppExitCode::Failure;
                        };
                        Some((fd, object))
                    } else {
                        None
                    };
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
                    owned_read = Some((owner, read, held));
                    ostd::early_println!("JOINT published tid=2 segment=live");
                    regs.rax = 0;
                }
                #[cfg(any(feature = "redis-runtime", feature = "nginx"))]
                (95, new_mask) => regs.rax = threads.files.umask.swap((new_mask & 0o777) as u32, Ordering::AcqRel) as usize,
                #[cfg(any(feature = "redis-runtime", feature = "nginx"))]
                (79, address) => {
                    #[cfg(all(feature = "redis-runtime", feature = "disk-file"))]
                    let cwd = b"/volume\0";
                    #[cfg(not(all(feature = "redis-runtime", feature = "disk-file")))]
                    let cwd = b"/\0";
                    if regs.rsi < cwd.len() {
                        regs.rax = (-34isize) as usize;
                    } else {
                        user_access!(
                            space
                                .writer(address, cwd.len())
                                .and_then(|mut writer| writer.write_val(cwd))
                        );
                        regs.rax = cwd.len();
                    }
                }
                #[cfg(feature = "redis-runtime")]
                (4 | 6, _) => regs.rax = (-2isize) as usize,
                #[cfg(feature = "redis-runtime")]
                (8, _) => regs.rax = (-29isize) as usize,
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
                    regs.rax = threads.files.pin(fd as i32).map_or(-9, |object| object.flags(
                        4,
                        if on != 0 { descriptor::NONBLOCK } else { 0 },
                    )) as usize;
                }
                #[cfg(feature = "redis-runtime")]
                // The single-process runtime has no child address space.
                // Reject fork without terminating the requesting server.
                (57 | 99 | 38 | 157 | 221, _) => regs.rax = (-38isize) as usize,
                #[cfg(all(feature = "redis-runtime", feature = "disk-file"))]
                (16, fd) => {
                    regs.rax = if threads.files.pin(fd as i32).is_some() { -25isize } else { -9isize } as usize;
                }
                #[cfg(feature = "nginx")]
                (204, _) => {
                    regs.rax = (-38isize) as usize;
                }
                (24, _) => {
                    ostd::task::Task::yield_now();
                    regs.rax = 0;
                }
                (23, nfds) => {
                    #[cfg(feature = "nginx-quit-check")]
                    if draining && !(0..descriptor::FD_LIMIT).any(|i| {
                        threads.files.pin(i).is_some_and(|o| o.is_tcp_stream())
                    }) {
                        draining = false;
                        let rc = signals::send(&threads, Some(1), thread_id, 3);
                        ostd::early_println!("DRAIN streams=0 QUIT rc={}", rc);
                        if rc != 0 { return AppExitCode::Failure; }
                        regs.rax = (-4isize) as usize;
                        continue;
                    }
                    regs.rax = select::wait(
                        &threads,
                        target,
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
                (12, requested) => regs.rax = threads.memory.lock().brk(&space, requested),
                (9, requested) => {
                    regs.rax = threads.memory.lock().mmap(&space, &threads.files,
                        [requested, regs.rsi, regs.rdx, regs.r10, regs.r8, regs.r9])
                        .unwrap_or_else(|e| e as usize);
                }
                (26, addr) => {
                    regs.rax = threads.memory.lock().sync(addr, regs.rsi, regs.rdx)
                        .unwrap_or_else(|e| e as usize);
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
                        threads.signals.lock().action(signal, updated)
                    };
                    if regs.rdx != 0 {
                        let mut writer = user_access!(space.writer(regs.rdx, 32));
                        for cell in old_action {
                            user_access!(writer.write_val(&cell));
                        }
                    }
                    regs.rax = 0;
                }
                (13, _) => regs.rax = (-22isize) as usize,
                (14, how) if regs.r10 == 8 && how <= 2 => {
                    let old_mask = signal_mask;
                    if regs.rsi != 0 {
                        let updated = user_access!(
                            space
                                .reader(regs.rsi, 8)
                                .and_then(|mut reader| reader.read_val::<u64>())
                        );
                        signal_mask = rules::mask(how as u32, old_mask, updated).unwrap();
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
                (14, _) => regs.rax = (-22isize) as usize,
                (10, address) => {
                    regs.rax = threads.memory.lock().protect(&space, address, regs.rsi, regs.rdx)
                        .unwrap_or_else(|e| e as usize);
                }
                (56, flags) => {
                    let request = task::Request {
                        flags,
                        stack: regs.rsi,
                        parent_tid: regs.rdx,
                        child_tid: regs.r10,
                        tls: regs.r8,
                    };
                    regs.rax = task::spawn(
                        &threads, &space, parent_context.unwrap(), signal_mask, request,
                    ).map_or_else(|errno| errno as usize, |tid| tid as usize);
                }
                // musl realloc falls back to allocating and copying on mremap failure.
                #[cfg(any(feature = "graph-bfs", feature = "graph-bfs-http"))]
                (25, _) => regs.rax = (-38isize) as usize,
                (202, address) if !rules::aligned(address) => regs.rax = (-22isize) as usize,
                (202, address) if regs.rsi & !128 == 0 => {
                    let key = rules::LocalKey { address, private: regs.rsi & 128 != 0 };
                    let result = threads.futex_wait(target, &space, key, regs.rdx as u32, regs.r10);
                    if result == -4 && rules::restartable_wait(regs.r10 != 0) {
                        delivery.interrupted = Some(202);
                    }
                    regs.rax = result as usize;
                }
                (202, address) if regs.rsi & !128 == 1 => {
                    let key = rules::LocalKey { address, private: regs.rsi & 128 != 0 };
                    regs.rax = threads.wake(key, rules::wake_limit(regs.rdx as u32));
                }
                (202, _) => regs.rax = (-38isize) as usize,
                (11, address) => {
                    regs.rax = threads.memory.lock().remove(&space, address, regs.rsi)
                        .unwrap_or_else(|e| e as usize);
                }
                #[cfg(feature = "object-event")]
                (2 | 257, _) => regs.rax = (-38isize) as usize,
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
                    if cfg!(any(feature = "nginx", feature = "redis-runtime")) || path == "/etc/localtime"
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
                        threads.socket_io(target, fd as i32, &object, recv)
                    } as usize;
                    #[cfg(feature = "nginx-quit-check")]
                    if !draining && (regs.rax as isize) > 0 && object.is_tcp_stream() {
                        if !(0..descriptor::FD_LIMIT).any(|i| {
                            threads.files.pin(i).is_some_and(|o| o.stop_listening())
                        }) {
                            return AppExitCode::Failure;
                        }
                        draining = true;
                        ostd::early_println!("DRAIN listener retired active fd={}", fd);
                    }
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
                    regs.rax = match threads.send_message(target, &space, fd as i32, regs.rsi, regs.rdx) {
                        Ok(sent) => sent as usize,
                        Err(errno) => errno as usize,
                    };
                }
                #[cfg(not(feature = "eventfd"))]
                (290, _) => regs.rax = (-38isize) as usize,
                #[cfg(not(feature = "epoll"))]
                (291 | 233 | 232 | 281, _) => regs.rax = (-38isize) as usize,
                #[cfg(feature = "epoll")]
                (291, flags) if flags & !descriptor::CLOEXEC == 0 => {
                    regs.rax = threads.files.epoll(flags) as usize;
                }
                #[cfg(feature = "eventfd")]
                (290, initial) if regs.rsi & !descriptor::OPEN_FLAGS == 0 => {
                    regs.rax = threads.files.eventfd(initial as u32, regs.rsi) as usize;
                }
                #[cfg(feature = "eventfd")]
                (290, _) => regs.rax = (-22isize) as usize,
                (293, addr) if regs.rsi & !descriptor::OPEN_FLAGS == 0 => {
                    regs.rax = threads.files.pipe(&space, addr, regs.rsi) as usize;
                }
                #[cfg(feature = "epoll")]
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
                #[cfg(feature = "epoll")]
                (232 | 281, epoll)
                    if (regs.rax == 232 || regs.r8 == 0) && (1..=i32::MAX as usize / 12).contains(&regs.rdx) =>
                {
                    regs.rax = threads.wait_events(
                        target,
                        &space,
                        epoll as i32,
                        regs.rsi,
                        regs.rdx,
                        regs.r10 as i32,
                    ) as usize;
                }
                (72, fd) => {
                    regs.rax = threads.files.flags(fd as i32, regs.rsi, regs.rdx) as usize;
                }
                (3, fd) => {
                    regs.rax = threads.files.close(fd as i32) as usize;
                    threads.changes.notify();
                }
                #[cfg(feature = "file-service")]
                (32, fd) if fd as i32 != 1 && fd as i32 != 2 => {
                    regs.rax = threads.files.dup_vfs(fd as i32) as usize;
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
                    #[cfg(feature = "file-service")]
                    if let Some(result) = descriptor::sequential_vfs(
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
                    regs.rax = threads.socket_io(target, fd as i32, &object, |files| {
                        files.read(&space, regs.rsi, regs.rdx)
                    }) as usize;
                    if regs.rax as isize > 0 || (regs.rax as isize == -14 && object.is_counter()) {
                        threads.changes.notify();
                    }
                }
                (19, fd) if fd >= 3 || (fd == 0 && APP_STDIN.is_some()) => {
                    regs.rax = threads
                        .read_vectors(target, &space, fd as i32, regs.rsi, regs.rdx)
                        .unwrap_or_else(|errno| errno) as usize;
                }
                (20, fd) if fd >= 3 => {
                    let Some(file) = threads.files.pin(fd as i32) else {
                        regs.rax = -9isize as usize;
                        continue;
                    };
                    regs.rax = read_iovecs(&space, regs.rsi, regs.rdx)
                        .map(|v| threads.socket_io(target, fd as i32, &file, |object| {
                            object.write_vectors(&space, &v, &threads.changes).unwrap_or_else(|e| e)
                        }))
                        .unwrap_or_else(|error| error) as usize;
                }
                (1, fd) if fd >= 3 => {
                    let Some(object) = threads.files.pin(fd as i32) else {
                        regs.rax = -9isize as usize;
                        continue;
                    };
                    #[cfg(feature = "file-service")]
                    if let Some(result) = descriptor::sequential_vfs(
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
                        regs.rax = threads.socket_io(target, fd as i32, &object, |files| {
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
                                Some(deadline) => threads.sleep(target, deadline, &space, regs.rsi),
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
                        Ok(deadline) => threads.sleep(target, deadline, &space,
                            if regs.rsi == 0 { regs.r10 } else { 0 }),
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
                    regs.rax = signals::send(&threads, None, tid as u32, regs.rsi as i32) as usize;
                }
                (234, pid) => {
                    regs.rax = signals::send(&threads, Some(pid as u32), regs.rsi as u32, regs.rdx as i32) as usize;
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
    threads.signals.lock().retire(thread_id);
    #[cfg(feature = "exit-read-check")]
    if let Some((owner, read, held)) = owned_read {
        let pending = read.pending();
        if let Some((fd, object)) = held {
            let released = threads.files.check_exit_pin(fd, object);
            ostd::early_println!("FD81 retired={} pending={}", released, pending);
        }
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
    aster_task_abi::retire_tid(
        clear_child_tid.take(),
        |addr, zero| {
            let _ = space.writer(addr, size_of::<u32>())
                .and_then(|mut writer| writer.write_val(&zero));
        },
        |addr| { threads.wake(rules::LocalKey { address: addr, private: false }, 1); },
    );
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
