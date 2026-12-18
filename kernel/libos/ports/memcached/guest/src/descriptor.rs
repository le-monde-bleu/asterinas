// SPDX-License-Identifier: MPL-2.0
use alloc::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
    vec::Vec,
};

#[cfg(feature = "network")]
use aster_libos::net::{
    IpEndpoint, Ipv4Address, Ipv4Cidr, UdpIpv4,
    tcp::{TcpBufferSizes, TcpIpv4Listener, TcpStream},
};
use aster_libos::readiness::{ReadinessNotifier, ReadinessSource};
#[cfg(feature = "network")]
use ostd::mm::FallibleVmRead;
use ostd::{
    mm::{FallibleVmWrite, VmSpace},
    sync::Mutex,
};

use super::stream_file::StreamFile;

#[cfg(feature = "file-service")]
mod vfs_file;
#[cfg(feature = "disk-file")]
pub(super) use vfs_file::vectors_vfs;
#[cfg(feature = "disk-file")]
pub(crate) use vfs_file::check_storage;
#[cfg(feature = "file-service")]
pub(crate) use vfs_file::{
    handles_syscall as handles_vfs_syscall, positioned_vfs, sequential_vfs,
};

pub const NONBLOCK: usize = 0x800;
pub const CLOEXEC: usize = 0x8_0000;
pub const OPEN_FLAGS: usize = NONBLOCK | CLOEXEC;
pub const FD_LIMIT: i32 = 1024;
const PIPE_CAPACITY: usize = 4096;
const RANDOM_READ_LIMIT: usize = 1024 * 1024;
#[cfg(feature = "network")]
const GUEST_IPV4: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
#[cfg(feature = "network")]
const GATEWAY: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);

pub struct Files {
    #[cfg(any(feature = "redis-runtime", feature = "nginx"))]
    pub(super) umask: core::sync::atomic::AtomicU32,
    table: Mutex<Table>,
    stream_files: Mutex<BTreeMap<Vec<u8>, Arc<Mutex<StreamFile>>>>,
    stdin: Mutex<Option<&'static [u8]>>,
    #[cfg(feature = "file-service")]
    vfs: Mutex<vfs_file::Volume>,
    #[cfg(feature = "record-lock")]
    lock_sets: Mutex<BTreeMap<u64, alloc::sync::Weak<vfs_file::Records>>>,
}

// Only numbering, publication, close tickets and interest membership live
// under this lock. Never take a backend/object lock while holding it.
struct Table {
    entries: aster_fd_table::FdTable<Slot>,
    limit: i32,
}

struct Slot {
    // Only published entries inhabit the table. Claims live in FdTable.
    object: Arc<Object>,
    cloexec: bool,
    #[cfg(feature = "epoll")]
    interests: Option<BTreeMap<i32, Arc<Event>>>,
    #[cfg(feature = "disk-file")]
    closing: Option<Arc<()>>,
}

pub(super) struct Object {
    entry: Mutex<Entry>,
    #[cfg(feature = "file-service")]
    vfs: Option<Arc<Mutex<vfs_file::Handle>>>,
    #[cfg(feature = "record-lock")]
    records: Option<Arc<vfs_file::Records>>,
}

struct Entry {
    kind: Kind,
    // Stream/readiness state only. Regular files use Handle::Regular.state.
    nonblocking: bool,
}

impl aster_fd_table::Descriptor for Slot {
    type Object = Object;
    type Owner = ();

    fn object(&self) -> &Arc<Object> {
        &self.object
    }

    fn on_close(&self, _: &()) {
        // POSIX locks belong to our single process. Closing any descriptor
        // for this inode releases them, even if another open remains.
        #[cfg(feature = "record-lock")]
        if let Some(set) = &self.object.records {
            set.lock().clear();
        }
    }
}

impl Slot {
    fn new(kind: Kind, flags: usize) -> Self {
        #[cfg(feature = "epoll")]
        let interests = matches!(kind, Kind::Epoll).then(BTreeMap::new);
        Self {
            object: Arc::new(Object {
                #[cfg(feature = "file-service")]
                vfs: None,
                #[cfg(feature = "record-lock")]
                records: None,
                entry: Mutex::new(Entry {
                    kind,
                    nonblocking: flags & NONBLOCK != 0,
                }),
            }),
            cloexec: flags & CLOEXEC != 0,
            #[cfg(feature = "epoll")]
            interests,
            #[cfg(feature = "disk-file")]
            closing: None,
        }
    }
}

impl Table {
    fn live(&self, fd: i32) -> Option<&Arc<Object>> {
        self.entries.opened(fd as usize)
    }
}

#[cfg(any(feature = "network", feature = "file-service"))]
struct OpenTable<'a>(&'a Mutex<Table>);

#[cfg(any(feature = "network", feature = "file-service"))]
impl aster_fd_table::Access for OpenTable<'_> {
    type Entry = Slot;

    fn with<R>(&self, op: impl FnOnce(&mut aster_fd_table::FdTable<Slot>, core::ops::Range<usize>) -> R) -> R {
        let mut table = self.0.lock();
        let limit = table.limit as usize;
        op(&mut table.entries, 3..limit)
    }
}

#[cfg(any(feature = "network", feature = "file-service"))]
type Reservation<'a> = aster_fd_table::Reservation<OpenTable<'a>>;

impl Files {
    pub fn new(stdin: Option<&'static [u8]>) -> Self {
        Self {
            table: Mutex::new(Table {
                entries: aster_fd_table::FdTable::new(),
                limit: FD_LIMIT,
            }),
            #[cfg(any(feature = "redis-runtime", feature = "nginx"))]
            umask: core::sync::atomic::AtomicU32::new(0o022),
            stream_files: Mutex::new(BTreeMap::new()),
            stdin: Mutex::new(stdin),
            #[cfg(feature = "file-service")]
            vfs: Mutex::new(vfs_file::Volume::new()),
            #[cfg(feature = "record-lock")]
            lock_sets: Mutex::new(BTreeMap::new()),
        }
    }

    pub(super) fn pin(&self, fd: i32) -> Option<Arc<Object>> {
        aster_event_wait::resolve(Some(fd), |fd| self.table.lock().live(fd).cloned())
    }

    // Private exit-read-check proof. The survivor has closed every old alias
    // and reused the number. No table lock may be held across the last drop.
    #[cfg(feature = "exit-read-check")]
    pub(super) fn check_exit_pin(&self, fd: i32, object: Arc<Object>) -> bool {
        let Some(current) = self.pin(fd) else {
            return false;
        };
        if Arc::ptr_eq(&object, &current) {
            return false;
        }
        let old_object = Arc::downgrade(&object);
        let Some(handle) = object.vfs.as_ref() else {
            return false;
        };
        let old_handle = Arc::downgrade(handle);
        drop(object);
        old_object.upgrade().is_none()
            && old_handle.upgrade().is_none()
            && self.attached(fd, &current)
    }

    pub(super) fn attached(&self, fd: i32, object: &Arc<Object>) -> bool {
        self.table
            .lock()
            .live(fd)
            .is_some_and(|o| Arc::ptr_eq(o, object))
    }

    #[cfg(feature = "file-service")]
    fn reserve(&self) -> Result<Reservation<'_>, isize> {
        Reservation::acquire(OpenTable(&self.table)).ok_or(-24isize)
    }
}

enum Kind {
    Console(usize),
    #[cfg(feature = "network")]
    TcpSocket(Option<u16>),
    #[cfg(feature = "network")]
    Listener(TcpIpv4Listener, u16, usize),
    #[cfg(feature = "network")]
    Stream(TcpStream, IpEndpoint, u16),
    #[cfg(feature = "network")]
    UdpUnbound {
        reuse: bool,
    },
    #[cfg(feature = "network")]
    Udp(UdpIpv4),
    #[cfg(feature = "eventfd")]
    Counter(u64),
    PipeRead(Arc<Mutex<VecDeque<u8>>>),
    PipeWrite(Arc<Mutex<VecDeque<u8>>>),
    StreamFile(Arc<Mutex<StreamFile>>),
    Random,
    #[cfg(feature = "file-service")]
    RegularFile,
    #[cfg(feature = "epoll")]
    Epoll,
}

#[cfg(feature = "epoll")]
#[derive(Clone, Copy)]
pub(super) struct Event {
    events: u32,
    data: u64,
}

impl Files {
    pub fn create_stream_file(&self, path: &[u8], flags: usize) -> isize {
        let mut names = self.stream_files.lock();
        if names.contains_key(path) {
            return -17;
        }
        if names.len() >= FD_LIMIT as usize {
            return -28;
        }
        let file = Arc::new(Mutex::new(StreamFile::default()));
        let fd = self.insert(Kind::StreamFile(file.clone()), flags);
        if fd >= 0 {
            names.insert(path.to_vec(), file);
        }
        fd as isize
    }

    pub fn unlink_stream_file(&self, path: &[u8]) -> isize {
        let retired = self.stream_files.lock().remove(path);
        retired.map_or(-2, |_| 0)
    }

    pub fn stream_file(&self, fd: i32) -> Result<Arc<Mutex<StreamFile>>, isize> {
        let object = self.pin(fd).ok_or(-9isize)?;
        match &object.entry.lock().kind {
            Kind::StreamFile(file) => Ok(file.clone()),
            _ => Err(-19),
        }
    }

    pub fn open_random(&self, flags: usize) -> isize {
        self.insert(Kind::Random, flags) as isize
    }
}

#[cfg(feature = "network")]
impl Files {
    pub fn socket(&self, flags: usize) -> i32 {
        self.insert(Kind::TcpSocket(None), flags)
    }

    pub fn udp_socket(&self, flags: usize) -> i32 {
        self.insert(Kind::UdpUnbound { reuse: false }, flags)
    }

    pub fn bind(&self, fd: i32, space: &VmSpace, address: usize, length: usize) -> isize {
        let local = match read_endpoint(space, address, length) {
            Ok(local) => local,
            Err(errno) => return errno,
        };
        if local.addr != GUEST_IPV4.into() && local.addr != Ipv4Address::UNSPECIFIED.into() {
            return -99;
        }
        let Some(object) = self.pin(fd) else {
            return -9;
        };
        let mut entry = object.entry.lock();
        match &mut entry.kind {
            Kind::TcpSocket(bound) => *bound = Some(local.port),
            Kind::UdpUnbound { reuse } => {
                let guest = Ipv4Cidr::new(GUEST_IPV4, 24);
                let Ok(socket) = UdpIpv4::bind_with_reuse(guest, GATEWAY, local.port, *reuse)
                else {
                    return -98;
                };
                entry.kind = Kind::Udp(socket);
            }
            _ => return -22,
        }
        0
    }

    pub fn connect_datagram(
        &self,
        fd: i32,
        space: &VmSpace,
        address: usize,
        length: usize,
    ) -> isize {
        let Some(object) = self.pin(fd) else {
            return -9;
        };
        let entry = object.entry.lock();
        let Kind::Udp(socket) = &entry.kind else {
            return -95;
        };
        let peer = match read_endpoint(space, address, length) {
            Ok(peer) if peer.port != 0 && peer.addr != Ipv4Address::UNSPECIFIED.into() => peer,
            Ok(_) => return -22,
            Err(errno) => return errno,
        };
        socket.set_peer(Some(peer));
        0
    }

    pub fn listen(&self, fd: i32, backlog: usize) -> isize {
        let Some(object) = self.pin(fd) else {
            return -9;
        };
        let mut entry = object.entry.lock();
        #[cfg(feature = "nginx")]
        if matches!(entry.kind, Kind::Listener(_, _, previous) if previous == backlog) {
            // Repeating listen must retain the existing accept queue.
            return 0;
        }
        let Kind::TcpSocket(Some(port)) = entry.kind else {
            return -22;
        };
        let local = Ipv4Cidr::new(GUEST_IPV4, 24);
        let Ok(listener) = TcpIpv4Listener::bind_with_buffers(
            local, GATEWAY, port, backlog.max(1), tcp_buffers()
        ) else {
            return -98;
        };
        entry.kind = Kind::Listener(listener, port, backlog);
        0
    }

    fn write_peer(space: &VmSpace, peer: IpEndpoint, addr: usize, addrlen: usize) -> Option<()> {
        let core::net::IpAddr::V4(ip) = core::net::IpAddr::from(peer.addr) else {
            return None;
        };
        let port = peer.port;
        let length = space.reader(addrlen, 4).ok()?.read_val::<u32>().ok()?;
        if length < 16 {
            return None;
        }
        let mut writer = space.writer(addr, 16).ok()?;
        writer.write_val(&2u16).ok()?;
        writer.write_val(&port.to_be_bytes()).ok()?;
        writer.write_val(&ip.octets()).ok()?;
        writer.write_val(&[0u8; 8]).ok()?;
        space.writer(addrlen, 4).ok()?.write_val(&16u32).ok()?;
        Some(())
    }

    pub fn accept(
        &self,
        fd: i32,
        space: &VmSpace,
        addr: usize,
        addrlen: usize,
        flags: usize,
    ) -> isize {
        let Some((reserved, object)) = Reservation::acquire_with(OpenTable(&self.table), |entries| {
            entries.opened(fd as usize).cloned()
        }) else {
            return -24;
        };
        let Some(object) = object else { return -9 };
        let entry = object.entry.lock();
        let Kind::Listener(listener, port, _) = &entry.kind else {
            return -22;
        };
        let Some((stream, peer)) = listener.accept_with_peer() else {
            return -11;
        };
        let port = *port;
        drop(entry);
        if addr != 0 && Self::write_peer(space, peer, addr, addrlen).is_none() {
            return -14;
        }
        reserved.publish(Slot::new(Kind::Stream(stream, peer, port), flags)) as isize
    }

    pub fn peer(&self, fd: i32, space: &VmSpace, addr: usize, addrlen: usize) -> isize {
        let Some(object) = self.pin(fd) else {
            return -9;
        };
        let entry = object.entry.lock();
        let Some(peer) = (match &entry.kind {
            Kind::Stream(_, peer, _) => Some(*peer),
            Kind::Udp(socket) => socket.peer(),
            _ => None,
        }) else {
            return -107;
        };
        if Self::write_peer(space, peer, addr, addrlen).is_some() {
            0
        } else {
            -14
        }
    }

    pub fn local(&self, fd: i32, space: &VmSpace, addr: usize, addrlen: usize) -> isize {
        let Some(object) = self.pin(fd) else {
            return -9;
        };
        let entry = object.entry.lock();
        let endpoint = match &entry.kind {
            Kind::TcpSocket(Some(port)) | Kind::Listener(_, port, _) | Kind::Stream(_, _, port) => {
                IpEndpoint::new(GUEST_IPV4.into(), *port)
            }
            Kind::Udp(socket) => socket.local_endpoint(),
            _ => return -88,
        };
        Self::write_peer(space, endpoint, addr, addrlen).map_or(-14, |_| 0)
    }

    pub fn get_socket_option(
        &self,
        fd: i32,
        space: &VmSpace,
        level: usize,
        option: usize,
        address: usize,
        length: usize,
    ) -> isize {
        let Some(object) = self.pin(fd) else {
            return -9;
        };
        let entry = object.entry.lock();
        let (receive, send) = match &entry.kind {
            Kind::Udp(socket) => socket.buffer_sizes(),
            Kind::TcpSocket(_) | Kind::Listener(..) | Kind::Stream(..) => {
                let sizes = tcp_buffers();
                (sizes.receive(), sizes.send())
            }
            _ => return -88,
        };
        // nginx select revalidates descriptors with SO_TYPE. ENOPROTOOPT
        // would make it permanently remove a live listener from its fd set.
        let value = match (level, option) {
            (1, 3) => match &entry.kind {
                Kind::Udp(..) => 2, // SOCK_DGRAM
                _ => 1, // SOCK_STREAM, validated above
            },
            (1, 7) => send,
            (1, 8) => receive,
            _ => return -92,
        };
        drop(entry);
        write_socket_option(
            space,
            address,
            length,
            &i32::try_from(value).unwrap().to_ne_bytes(),
        )
    }

    pub fn socket_option(
        &self,
        fd: i32,
        level: usize,
        option: usize,
        space: &VmSpace,
        value: usize,
        len: usize,
    ) -> isize {
        let Some(object) = self.pin(fd) else {
            return -9;
        };
        let mut entry = object.entry.lock();
        if let Kind::UdpUnbound { reuse } = &mut entry.kind {
            if (level, option) != (1, 2) {
                return -92;
            }
            if len < 4 {
                return -22;
            }
            let Ok(enabled) = space
                .reader(value, 4)
                .and_then(|mut reader| reader.read_val::<i32>())
            else {
                return -14;
            };
            *reuse = enabled != 0;
            return 0;
        }
        if matches!(entry.kind, Kind::Udp(_)) {
            return -92;
        }
        if !matches!(
            entry.kind,
            Kind::TcpSocket(_) | Kind::Listener(..) | Kind::Stream(..)
        ) {
            return -88;
        }
        if matches!((level, option), (1, 2 | 9 | 13 | 15) | (6, 1)) {
            0
        } else {
            -92
        }
    }
}

impl Files {
    pub fn dup_console(&self, fd: usize) -> i32 {
        self.insert(Kind::Console(fd), 0)
    }
}

impl Object {
    pub fn console_target(&self) -> Option<usize> {
        match self.entry.lock().kind {
            Kind::Console(target) => Some(target),
            _ => None,
        }
    }

    #[cfg(feature = "network")]
    pub fn is_udp(&self) -> bool {
        matches!(self.entry.lock().kind, Kind::Udp(_))
    }
}

impl Files {
    pub fn read_stdin(&self, space: &VmSpace, addr: usize, len: usize) -> isize {
        Self::copy_stdin(&mut self.stdin.lock(), space, addr, len)
    }

    pub(super) fn read_vectors(
        &self,
        file: Option<&Object>,
        fd: i32,
        space: &VmSpace,
        vectors: &[(usize, usize)],
    ) -> Result<isize, isize> {
        // Keep competing readers out of the middle of a single vector, even
        // when close detaches our object. Empty vectors need no descriptor.
        if vectors.iter().all(|&(_, len)| len == 0) {
            return Ok(0);
        }
        let mut entry = file.map(|o| o.entry.lock());
        let mut stdin = (fd == 0).then(|| self.stdin.lock());
        aster_io_abi::vectors(vectors.iter().copied(), |base, length, _| {
            if let Some(input) = stdin.as_mut() {
                Self::copy_stdin(input, space, base, length)
            } else if let Some(entry) = entry.as_mut() {
                entry.read(space, base, length)
            } else {
                -9
            }
        })
    }

    fn copy_stdin(
        stdin: &mut Option<&'static [u8]>,
        space: &VmSpace,
        addr: usize,
        len: usize,
    ) -> isize {
        let Some(input) = stdin.as_mut() else {
            return -9;
        };
        let count = len.min(input.len());
        if count == 0 {
            return 0;
        }
        let Ok(mut writer) = space.writer(addr, count) else {
            return -14;
        };
        let mut reader = ostd::mm::VmReader::from(&input[..count]);
        match writer.write_fallible(&mut reader) {
            Ok(written) | Err((_, written)) if written != 0 => {
                *input = &input[written..];
                written as isize
            }
            Ok(_) => 0,
            Err(_) => -14,
        }
    }
}

impl Object {
    pub fn read(&self, space: &VmSpace, addr: usize, len: usize) -> isize {
        self.entry.lock().read(space, addr, len)
    }
}

impl Entry {
    fn read(&mut self, space: &VmSpace, addr: usize, len: usize) -> isize {
        let entry = self;
        let Ok(mut writer) = space.writer(addr, len) else {
            return -14;
        };
        match &mut entry.kind {
            #[cfg(feature = "network")]
            Kind::Udp(socket) => receive_udp(socket, space, addr, len, None, false),
            Kind::Random => {
                let mut written = 0;
                let limit = len.min(RANDOM_READ_LIMIT);
                while written < limit {
                    let Some(random) = ostd::arch::read_random() else {
                        return if written == 0 { -5 } else { written as isize };
                    };
                    let bytes = random.to_ne_bytes();
                    let count = (limit - written).min(bytes.len());
                    let mut source = ostd::mm::VmReader::from(&bytes[..count]);
                    if writer.write_fallible(&mut source).is_err() {
                        return if written == 0 { -14 } else { written as isize };
                    }
                    written += count;
                }
                written as isize
            }
            #[cfg(feature = "eventfd")]
            Kind::Counter(counter) if len >= 8 => {
                let Some(value) = aster_file::eventfd::consume(counter, false) else {
                    return -11;
                };
                // Like EventFile::try_read, a copy fault does not undo consumption.
                if writer.write_val(&value).is_err() {
                    return -14;
                }
                8
            }
            #[cfg(feature = "network")]
            Kind::Stream(stream, ..) => {
                let mut buffer = alloc::vec![0; len.min(64 * 1024)];
                match stream.recv(&mut buffer) {
                    Ok(Some(received)) => {
                        let mut source = ostd::mm::VmReader::from(&buffer[..received]);
                        match writer.write_fallible(&mut source) {
                            Ok(n) => n as isize,
                            Err((_, 0)) => -14,
                            Err((_, n)) => n as isize,
                        }
                    }
                    Ok(None) => -11,
                    Err(_) => -104,
                }
            }
            Kind::PipeRead(input) => {
                let mut bytes = input.lock();
                let count = len.min(bytes.len());
                if count == 0 && len != 0 {
                    return -11;
                }
                for _ in 0..count {
                    if writer.write_val(bytes.front().unwrap()).is_err() {
                        return -14;
                    }
                    bytes.pop_front();
                }
                count as isize
            }
            _ => -22,
        }
    }
}

#[cfg(feature = "network")]
impl Object {
    pub fn recvfrom(
        &self,
        space: &VmSpace,
        addr: usize,
        len: usize,
        flags: usize,
        source: [usize; 2],
    ) -> isize {
        let entry = self.entry.lock();
        #[cfg(feature = "nginx")]
        if matches!(entry.kind, Kind::Stream(..)) && flags == 0 && source == [0, 0] {
            drop(entry);
            return self.read(space, addr, len);
        }
        let Kind::Udp(socket) = &entry.kind else {
            return -95;
        };
        const MSG_TRUNC: usize = 0x20;
        const MSG_DONTWAIT: usize = 0x40;
        if flags & !(MSG_TRUNC | MSG_DONTWAIT) != 0 {
            return -95;
        }
        let peer = (source[0] != 0).then_some(source);
        receive_udp(socket, space, addr, len, peer, flags & MSG_TRUNC != 0)
    }
}

impl Files {
    fn insert(&self, kind: Kind, flags: usize) -> i32 {
        let slot = Slot::new(kind, flags);
        let result = {
            let mut table = self.table.lock();
            let limit = table.limit as usize;
            table.entries.install(slot, 3..limit)
        };
        result.map_or(-24, |fd| fd as i32)
    }

    pub fn set_limit(&self, limit: i32) {
        self.table.lock().limit = limit;
    }

    #[cfg(feature = "epoll")]
    pub fn epoll(&self, flags: usize) -> i32 {
        self.insert(Kind::Epoll, flags)
    }

    #[cfg(feature = "eventfd")]
    pub fn eventfd(&self, initial: u32, flags: usize) -> i32 {
        self.insert(Kind::Counter(u64::from(initial)), flags)
    }

    pub fn pipe(&self, space: &VmSpace, addr: usize, flags: usize) -> isize {
        // No published endpoints until copyout succeeds. Only the numbers
        // matter here, not the identity of any intervening occupant.
        loop {
            let preview = {
                let files = self.table.lock();
                files.entries.vacant::<2>(3..files.limit as usize)
            };
            let Some(pair) = preview else {
                return -24;
            };
            let Ok(mut writer) = space.writer(addr, 8) else {
                return -14;
            };
            if writer.write_val(&pair.map(|fd| fd as i32)).is_err() {
                return -14;
            }
            let bytes = Arc::new(Mutex::new(VecDeque::new()));
            let endpoints = [
                Slot::new(Kind::PipeRead(bytes.clone()), flags),
                Slot::new(Kind::PipeWrite(bytes), flags),
            ];
            let mut files = self.table.lock();
            let range = 3..files.limit as usize;
            if files.entries.vacant(range.clone()) != Some(pair) {
                continue;
            }
            let installed = files.entries.install_many(endpoints, range);
            drop(files);
            return match installed {
                Ok(actual) => {
                    debug_assert_eq!(actual, pair);
                    0
                }
                Err(_) => -24,
            };
        }
    }

    #[cfg(feature = "epoll")]
    pub fn ctl(
        &self,
        epoll: i32,
        operation: usize,
        fd: i32,
        space: &VmSpace,
        addr: usize,
    ) -> isize {
        if fd == epoll {
            return -22;
        }
        // Snapshot both identities and check errors before accessing user memory.
        let (poll, target) = {
            let table = self.table.lock();
            let (Some(poll), Some(target)) = (table.live(epoll), table.live(fd)) else {
                return -9;
            };
            let Some(events) = table
                .entries
                .get(epoll as usize)
                .and_then(|s| s.interests.as_ref())
            else {
                return -22;
            };
            match operation {
                1 if events.contains_key(&fd) => return -17,
                2 | 3 if !events.contains_key(&fd) => return -2,
                1..=3 => {}
                _ => return -22,
            }
            (poll.clone(), target.clone())
        };
        let event = if operation == 2 {
            None
        } else {
            let Ok(mut reader) = space.reader(addr, 12) else {
                return -14;
            };
            let Ok(events) = reader.read_val::<u32>() else {
                return -14;
            };
            let Ok(data) = reader.read_val::<u64>() else {
                return -14;
            };
            Some(Event { events, data })
        };
        let mut table = self.table.lock();
        if !table.live(epoll).is_some_and(|o| Arc::ptr_eq(o, &poll))
            || !table.live(fd).is_some_and(|o| Arc::ptr_eq(o, &target))
        {
            return -9;
        }
        let events = table
            .entries
            .get_mut(epoll as usize)
            .unwrap()
            .interests
            .as_mut()
            .unwrap();
        if events.contains_key(&fd) == (operation == 1) {
            return if operation == 1 { -17 } else { -2 };
        }
        if let Some(event) = event {
            events.insert(fd, Arc::new(event));
        } else {
            events.remove(&fd);
        }
        0
    }

    pub fn close(&self, fd: i32) -> isize {
        let mut files = self.table.lock();
        if files.live(fd).is_none() {
            return -9;
        }
        #[cfg(feature = "disk-file")]
        let reservation = if let Some(entry) = files.entries.get_mut(fd as usize)
            && let Some(handle) = entry.object.vfs.as_ref()
        {
            if entry.closing.is_some() {
                return -9;
            }
            let ticket = Arc::new(());
            entry.closing = Some(ticket.clone());
            let pin = handle.clone();
            drop(files);

            // Never hold the table lock during writeback or the handle
            // lock during revalidation. Other slots can progress meanwhile.
            let result = pin.lock().flush_pending();
            files = self.table.lock();
            let Some(entry) = files.entries.get_mut(fd as usize) else {
                drop(files);
                return -9;
            };
            if !entry
                .closing
                .as_ref()
                .is_some_and(|t| Arc::ptr_eq(t, &ticket))
                || !entry
                    .object
                    .vfs
                    .as_ref()
                    .is_some_and(|h| Arc::ptr_eq(h, &pin))
            {
                drop(files);
                return -9;
            }
            if let Err(error) = result {
                entry.closing = None;
                drop(files);
                return error;
            }
            Some((pin, ticket))
        } else {
            None
        };
        let Some(retired) = files.entries.detach(fd as usize, ()) else {
            return -9;
        };
        #[cfg(feature = "epoll")]
        for entry in files.entries.iter_mut() {
            if let Some(interests) = &mut entry.interests {
                interests.remove(&fd);
            }
        }
        aster_linux_ops::writeback::retire(files, retired);
        #[cfg(feature = "disk-file")]
        drop(reservation);
        0
    }
}

impl Files {
    pub(super) fn flags(&self, fd: i32, command: usize, value: usize) -> isize {
        if matches!(command, 1 | 2) {
            let mut table = self.table.lock();
            let Some(slot) = table.entries.get_mut(fd as usize) else {
                return -9;
            };
            if command == 1 {
                return isize::from(slot.cloexec);
            }
            slot.cloexec = value & 1 != 0;
            return 0;
        }
        self.pin(fd).map_or(-9, |o| o.flags(command, value))
    }
}

impl Object {
    pub fn flags(&self, command: usize, value: usize) -> isize {
        #[cfg(feature = "file-service")]
        if let Some(handle) = &self.vfs {
            let mut file = handle.lock();
            return match command {
                3 => file.status() as isize,
                4 => file.set_status(value).map_or_else(|error| error, |n| n as isize),
                _ => -22,
            };
        }
        let mut entry = self.entry.lock();
        match command {
            3 => {
                let mode = match entry.kind {
                    Kind::PipeRead(_) => 0,
                    Kind::PipeWrite(_) => 1,
                    _ => 2,
                };
                mode | if entry.nonblocking {
                    NONBLOCK as isize
                } else {
                    0
                }
            }
            4 => {
                entry.nonblocking = value & NONBLOCK != 0;
                0
            }
            _ => -22,
        }
    }
}

impl Object {
    #[cfg(feature = "network")]
    #[cfg(feature = "nginx-quit-check")]
    pub(super) fn stop_listening(&self) -> bool {
        let mut entry = self.entry.lock();
        if !matches!(entry.kind, Kind::Listener(..)) {
            return false;
        }
        // Keep the fd valid for select and nginx's own close. Drop the
        // listening endpoint outside both locks, leaving accepted streams live.
        let listener = core::mem::replace(&mut entry.kind, Kind::TcpSocket(None));
        drop(entry);
        drop(listener);
        true
    }

    #[cfg(feature = "network")]
    pub(super) fn is_tcp_stream(&self) -> bool {
        matches!(self.entry.lock().kind, Kind::Stream(..))
    }

    #[cfg(feature = "disk-file")]
    pub(super) fn is_regular_or_directory(&self) -> bool {
        self.vfs.is_some()
    }

    pub(super) fn write_vectors(
        &self,
        space: &VmSpace,
        vectors: &[(usize, usize)],
        changes: &ReadinessNotifier,
    ) -> Result<isize, isize> {
        let mut entry = self.entry.lock();
        let mut changed = false;
        let result = aster_io_abi::vectors(vectors.iter().copied(), |base, length, _| {
            entry.write(space, base, length, &mut changed)
        });
        drop(entry);
        if changed {
            changes.notify();
        }
        result
    }

    pub fn write(
        &self,
        space: &VmSpace,
        addr: usize,
        len: usize,
        changes: &ReadinessNotifier,
    ) -> isize {
        let mut changed = false;
        let result = self.entry.lock().write(space, addr, len, &mut changed);
        if changed {
            changes.notify();
        }
        result
    }
}

impl Entry {
    fn write(
        &mut self,
        space: &VmSpace,
        addr: usize,
        len: usize,
        changed: &mut bool,
    ) -> isize {
        let entry = self;
        let Ok(mut reader) = space.reader(addr, len) else {
            return -14;
        };
        let result = match &mut entry.kind {
            #[cfg(feature = "eventfd")]
            Kind::Counter(counter) if len >= 8 => {
                use aster_file::eventfd::{AddError, add};
                let Ok(value) = reader.read_val::<u64>() else {
                    return -14;
                };
                match add(counter, value) {
                    Ok(()) => 8,
                    Err(AddError::Invalid) => -22,
                    Err(AddError::WouldBlock) => -11,
                }
            }
            #[cfg(feature = "network")]
            Kind::Stream(stream, ..) => {
                let mut buffer = alloc::vec![0; len.min(64 * 1024)];
                let mut destination = ostd::mm::VmWriter::from(buffer.as_mut_slice());
                if reader.read_fallible(&mut destination).is_err() {
                    return -14;
                }
                match stream.send(&buffer) {
                    Ok(Some(sent)) => sent as isize,
                    Ok(None) => -11,
                    Err(_) => -32,
                }
            }
            #[cfg(feature = "network")]
            Kind::Udp(socket) => {
                let Some(peer) = socket.peer() else {
                    return -89;
                };
                if len > 65_507 {
                    return -90;
                }
                let mut data = alloc::vec![0; len];
                let mut destination = ostd::mm::VmWriter::from(data.as_mut_slice());
                if reader.read_fallible(&mut destination).is_err() {
                    return -14;
                }
                match socket.try_send_to(&data, peer) {
                    Ok(true) => len as isize,
                    Ok(false) => -11,
                    Err(_) => -90,
                }
            }
            Kind::PipeWrite(bytes) => {
                let mut bytes = bytes.lock();
                let count = len.min(PIPE_CAPACITY - bytes.len());
                if count == 0 && len > 0 {
                    return -11;
                }
                for _ in 0..count {
                    let Ok(byte) = reader.read_val::<u8>() else {
                        return -14;
                    };
                    bytes.push_back(byte);
                }
                count as isize
            }
            _ => return -22,
        };
        let notify = match entry.kind {
            #[cfg(feature = "eventfd")]
            Kind::Counter(_) => true,
            Kind::PipeWrite(_) => true,
            _ => false,
        };
        if result > 0 && notify {
            *changed = true;
        }
        result
    }
}

impl Object {
    pub fn readiness_source(&self) -> Option<ReadinessSource> {
        match &self.entry.lock().kind {
            #[cfg(feature = "network")]
            Kind::Listener(listener, ..) => Some(listener.readiness_source()),
            #[cfg(feature = "network")]
            Kind::Stream(stream, ..) => Some(stream.readiness_source()),
            #[cfg(feature = "network")]
            Kind::Udp(socket) => Some(socket.readiness_source()),
            _ => None,
        }
    }

    pub fn blocking_io_source(&self) -> Option<ReadinessSource> {
        #[cfg(feature = "file-service")]
        if self.vfs.is_some() {
            return None;
        }
        let entry = self.entry.lock();
        if entry.nonblocking {
            return None;
        }
        match &entry.kind {
            #[cfg(feature = "network")]
            Kind::Stream(stream, ..) => Some(stream.readiness_source()),
            #[cfg(feature = "network")]
            Kind::Udp(socket) => Some(socket.readiness_source()),
            _ => None,
        }
    }

    pub(super) fn is_counter(&self) -> bool {
        #[cfg(feature = "eventfd")]
        if matches!(self.entry.lock().kind, Kind::Counter(_)) {
            return true;
        }
        false
    }

    pub fn readiness(&self) -> (bool, bool) {
        let entry = self.entry.lock();
        match &entry.kind {
            Kind::Console(target) => (*target == 0, *target != 0),
            #[cfg(feature = "eventfd")]
            Kind::Counter(value) => {
                let r = aster_file::eventfd::readiness(*value);
                (r.read, r.write)
            }
            Kind::PipeRead(bytes) => (!bytes.lock().is_empty(), false),
            Kind::PipeWrite(bytes) => (false, bytes.lock().len() < PIPE_CAPACITY),
            #[cfg(feature = "network")]
            Kind::Listener(listener, ..) => (listener.has_pending_connection(), false),
            #[cfg(feature = "network")]
            Kind::Stream(stream, ..) => stream.readiness(),
            #[cfg(feature = "network")]
            Kind::Udp(socket) => socket.readiness(),
            _ => (false, false),
        }
    }
}

#[cfg(feature = "epoll")]
impl Files {
    pub(super) fn interests(
        &self,
        epoll: i32,
        poll: &Arc<Object>,
    ) -> Result<Vec<(i32, Arc<Object>, Arc<Event>)>, isize> {
        let table = self.table.lock();
        if !table.live(epoll).is_some_and(|o| Arc::ptr_eq(o, poll)) {
            return Err(-9);
        }
        let events = table
            .entries
            .get(epoll as usize)
            .unwrap()
            .interests
            .as_ref()
            .ok_or(-22isize)?;
        Ok(events
            .iter()
            .filter_map(|(&fd, event)| Some((fd, table.live(fd)?.clone(), event.clone())))
            .collect())
    }

    pub(super) fn ready(
        &self,
        epoll: i32,
        poll: &Arc<Object>,
        snapshot: &[(i32, Arc<Object>, Arc<Event>)],
        space: &VmSpace,
        addr: usize,
        limit: usize,
    ) -> Option<isize> {
        let Ok(mut writer) = space.writer(addr, limit * 12) else {
            return Some(-14);
        };
        let mut written = 0;
        for (fd, object, interest) in snapshot {
            let entry = object.entry.lock();
            let observed = match &entry.kind {
                #[cfg(feature = "eventfd")]
                Kind::Counter(value) => {
                    let r = aster_file::eventfd::readiness(*value);
                    u32::from(r.read) | (u32::from(r.write) << 2)
                }
                Kind::PipeRead(bytes) => u32::from(!bytes.lock().is_empty()),
                Kind::PipeWrite(bytes) => {
                    if bytes.lock().len() < PIPE_CAPACITY {
                        4
                    } else {
                        0
                    }
                }
                #[cfg(feature = "network")]
                Kind::Listener(listener, ..) => u32::from(listener.has_pending_connection()),
                #[cfg(feature = "network")]
                Kind::Stream(stream, ..) => {
                    let (read, write) = stream.readiness();
                    u32::from(read) | (u32::from(write) << 2)
                }
                #[cfg(feature = "network")]
                Kind::Udp(socket) => {
                    let (read, write) = socket.readiness();
                    u32::from(read) | (u32::from(write) << 2)
                }
                _ => 0,
            } & interest.events;
            drop(entry);
            if observed == 0 {
                continue;
            }
            // Delivery linearizes here, before lock-free user copy. DEL/ADD
            // and MOD replace the token even with identical fd, data and file.
            {
                let table = self.table.lock();
                if !table.live(epoll).is_some_and(|o| Arc::ptr_eq(o, poll)) {
                    return Some(if written == 0 { -9 } else { written as isize });
                }
                let current = table.entries.get(epoll as usize)
                    .and_then(|slot| slot.interests.as_ref())
                    .and_then(|events| events.get(fd));
                if !current.is_some_and(|e| Arc::ptr_eq(e, interest))
                    || !table.live(*fd).is_some_and(|o| Arc::ptr_eq(o, object))
                {
                    continue;
                }
            }
            if writer.write_val(&observed).is_err() || writer.write_val(&interest.data).is_err() {
                return Some(-14);
            }
            written += 1;
            if written == limit {
                break;
            }
        }
        (written > 0).then_some(written as isize)
    }
}

#[cfg(feature = "network")]
fn read_endpoint(space: &VmSpace, address: usize, len: usize) -> Result<IpEndpoint, isize> {
    if len < 16 {
        return Err(-22);
    }
    let mut reader = space.reader(address, 16).map_err(|_| -14isize)?;
    let family = reader.read_val::<u16>().map_err(|_| -14isize)?;
    if family != 2 {
        return Err(-97);
    }
    let port = u16::from_be_bytes(reader.read_val().map_err(|_| -14isize)?);
    let ip = Ipv4Address::from(reader.read_val::<[u8; 4]>().map_err(|_| -14isize)?);
    Ok(IpEndpoint::new(ip.into(), port))
}

#[cfg(feature = "network")]
fn receive_udp(
    socket: &UdpIpv4,
    space: &VmSpace,
    address: usize,
    length: usize,
    source: Option<[usize; 2]>,
    report_full_len: bool,
) -> isize {
    let mut data = alloc::vec![0; length.min(65_507)];
    let Some((received, peer)) = socket.receive(|bytes, peer| {
        let copied = data.len().min(bytes.len());
        data[..copied].copy_from_slice(&bytes[..copied]);
        (bytes.len(), peer)
    }) else {
        return -11;
    };
    let copied = data.len().min(received);
    if copied != 0 {
        let Ok(mut writer) = space.writer(address, copied) else {
            return -14;
        };
        let mut reader = ostd::mm::VmReader::from(&data[..copied]);
        if writer.write_fallible(&mut reader).is_err() {
            return -14;
        }
    }
    if let Some([address, len]) = source
        && Files::write_peer(space, peer, address, len).is_none()
    {
        return -14;
    }
    (if report_full_len { received } else { copied }) as isize
}

#[cfg(feature = "network")]
fn write_socket_option(space: &VmSpace, address: usize, length: usize, value: &[u8]) -> isize {
    let result = (|| {
        let requested = space.reader(length, 4).ok()?.read_val::<u32>().ok()?;
        let bytes = &value[..value.len().min(requested as usize)];
        if !bytes.is_empty() {
            let mut source = ostd::mm::VmReader::from(bytes);
            space
                .writer(address, bytes.len())
                .ok()?
                .write_fallible(&mut source)
                .ok()?;
        }
        space
            .writer(length, 4)
            .ok()?
            .write_val(&(bytes.len() as u32))
            .ok()
    })();
    result.map_or(-14, |_| 0)
}

#[cfg(feature = "file-map")]
struct StreamLease(Arc<Mutex<StreamFile>>);

#[cfg(feature = "file-map")]
impl super::memory::Lease for StreamLease {}

#[cfg(feature = "file-map")]
impl Drop for StreamLease {
    fn drop(&mut self) {
        self.0.lock().release_mapping();
    }
}

#[cfg(feature = "file-map")]
impl Files {
    pub(super) fn mapping(&self, fd: i32, offset: usize, size: usize, shared: bool, write: bool)
        -> Result<Vec<super::memory::Page>, isize>
    {
        // Resolve once. The descriptor number can be reused immediately afterwards.
        let object = self.pin(fd).ok_or(-9isize)?;
        #[cfg(feature = "file-service")]
        if let Some(handle) = &object.vfs {
            return vfs_file::mapping(handle, offset, size, shared, write);
        }
        let file = match &object.entry.lock().kind {
            Kind::StreamFile(file) => file.clone(),
            _ => return Err(-19),
        };
        if offset != 0 || !shared { return Err(-95); }
        let mut guard = file.lock();
        let frames = guard.frames(size)?;
        let mut pages = Vec::new();
        pages.try_reserve_exact(frames.len()).map_err(|_| -12isize)?;
        let lease = Arc::new(StreamLease(file.clone()));
        for frame in frames {
            pages.push(super::memory::Page {
                frame: frame.clone(), may_write: true, lease: Some(lease.clone()),
            });
        }
        guard.mark_mapped();
        drop(guard);
        Ok(pages)
    }
}

#[cfg(feature = "network")]
fn tcp_buffers() -> TcpBufferSizes {
    // Static HTTP connections retain their queues while TCP finishes closing.
    // Match the WASI port's budget for short-lived connections.
    if cfg!(feature = "nginx") {
        use core::num::NonZeroUsize;
        TcpBufferSizes::new(
            NonZeroUsize::new(16 * 1024).unwrap(),
            NonZeroUsize::new(32 * 1024).unwrap(),
        )
        .unwrap()
    } else {
        TcpBufferSizes::default()
    }
}
