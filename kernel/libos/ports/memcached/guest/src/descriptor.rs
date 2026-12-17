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
use ostd::{
    mm::{FallibleVmWrite, VmSpace},
    sync::Mutex,
};

use super::stream_file::StreamFile;
#[cfg(feature = "network")]
use ostd::mm::FallibleVmRead;

#[cfg(feature = "sqlite-common")]
mod sqlite_file;
#[cfg(feature = "sqlite-ext2")]
pub(crate) use sqlite_file::check_storage;
#[cfg(feature = "sqlite-common")]
pub(crate) use sqlite_file::{
    handles_syscall as handles_sqlite_syscall, positioned_sqlite, read_sqlite,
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
    entries: aster_fd_table::FdTable<Entry>,
    stream_files: BTreeMap<Vec<u8>, Arc<Mutex<StreamFile>>>,
    limit: i32,
    stdin: Option<&'static [u8]>,
    #[cfg(feature = "sqlite-common")]
    sqlite: sqlite_file::Volume,
}

impl Files {
    pub fn new(stdin: Option<&'static [u8]>) -> Self {
        Self {
            entries: aster_fd_table::FdTable::new(),
            stream_files: BTreeMap::new(),
            limit: FD_LIMIT,
            stdin,
            #[cfg(feature = "sqlite-common")]
            sqlite: sqlite_file::Volume::new(),
        }
    }
}

struct Entry {
    // Each close attempt owns a distinct reservation, even for the same Arc.
    #[cfg(feature = "sqlite-ext2")]
    closing: Option<Arc<()>>,
    kind: Kind,
    nonblocking: bool,
    cloexec: bool,
}

impl Entry {
    fn new(kind: Kind, flags: usize) -> Self {
        Self {
            #[cfg(feature = "sqlite-ext2")]
            closing: None,
            kind,
            nonblocking: flags & NONBLOCK != 0,
            cloexec: flags & CLOEXEC != 0,
        }
    }
}

enum Kind {
    Console(usize),
    #[cfg(feature = "network")]
    TcpSocket(Option<u16>),
    #[cfg(feature = "network")]
    Listener(TcpIpv4Listener, u16),
    #[cfg(feature = "network")]
    Stream(TcpStream, IpEndpoint, u16),
    #[cfg(feature = "network")]
    UdpUnbound {
        reuse: bool,
    },
    #[cfg(feature = "network")]
    Udp(UdpIpv4),
    Counter(u64),
    PipeRead(Arc<Mutex<VecDeque<u8>>>),
    PipeWrite(Arc<Mutex<VecDeque<u8>>>),
    StreamFile(Arc<Mutex<StreamFile>>),
    Random,
    #[cfg(feature = "sqlite-common")]
    Sqlite(Arc<Mutex<sqlite_file::Handle>>),
    Epoll(BTreeMap<i32, Event>),
}

struct Event {
    events: u32,
    data: u64,
}

impl Files {
    pub fn create_stream_file(&mut self, path: &[u8], flags: usize) -> isize {
        if self.stream_files.contains_key(path) {
            return -17;
        }
        if self.stream_files.len() >= FD_LIMIT as usize {
            return -28;
        }
        let file = Arc::new(Mutex::new(StreamFile::default()));
        let fd = self.insert(Kind::StreamFile(file.clone()), flags, 3);
        if fd >= 0 {
            self.stream_files.insert(path.to_vec(), file);
        }
        fd as isize
    }

    pub fn unlink_stream_file(&mut self, path: &[u8]) -> isize {
        self.stream_files.remove(path).map_or(-2, |_| 0)
    }

    pub fn stream_file(&self, fd: i32) -> Result<Arc<Mutex<StreamFile>>, isize> {
        match &self.entries.get(fd as usize).ok_or(-9isize)?.kind {
            Kind::StreamFile(file) => Ok(file.clone()),
            _ => Err(-19),
        }
    }

    pub fn open_random(&mut self, flags: usize) -> isize {
        self.insert(Kind::Random, flags, 3) as isize
    }
}

#[cfg(feature = "network")]
impl Files {
    pub fn socket(&mut self, flags: usize) -> i32 {
        self.insert(Kind::TcpSocket(None), flags, 3)
    }

    pub fn udp_socket(&mut self, flags: usize) -> i32 {
        self.insert(Kind::UdpUnbound { reuse: false }, flags, 3)
    }

    pub fn bind(&mut self, fd: i32, space: &VmSpace, address: usize, length: usize) -> isize {
        let local = match read_endpoint(space, address, length) {
            Ok(local) => local,
            Err(errno) => return errno,
        };
        if local.addr != GUEST_IPV4.into() && local.addr != Ipv4Address::UNSPECIFIED.into() {
            return -99;
        }
        let Some(entry) = self.entries.get_mut(fd as usize) else {
            return -9;
        };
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
        let Some(entry) = self.entries.get(fd as usize) else {
            return -9;
        };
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

    pub fn listen(&mut self, fd: i32, backlog: usize) -> isize {
        let Some(entry) = self.entries.get_mut(fd as usize) else {
            return -9;
        };
        let Kind::TcpSocket(Some(port)) = entry.kind else {
            return -22;
        };
        let local = Ipv4Cidr::new(GUEST_IPV4, 24);
        let Ok(listener) = TcpIpv4Listener::bind(local, GATEWAY, port, backlog.max(1)) else {
            return -98;
        };
        entry.kind = Kind::Listener(listener, port);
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
        &mut self,
        fd: i32,
        space: &VmSpace,
        addr: usize,
        addrlen: usize,
        flags: usize,
    ) -> isize {
        if self.entries.vacant::<1>(3..self.limit as usize).is_none() {
            return -24;
        }
        let Some(entry) = self.entries.get(fd as usize) else {
            return -9;
        };
        let Kind::Listener(listener, port) = &entry.kind else {
            return -22;
        };
        let Some((stream, peer)) = listener.accept_with_peer() else {
            return -11;
        };
        if addr != 0 && Self::write_peer(space, peer, addr, addrlen).is_none() {
            return -14;
        }
        self.insert(Kind::Stream(stream, peer, *port), flags, 3) as isize
    }

    pub fn peer(&self, fd: i32, space: &VmSpace, addr: usize, addrlen: usize) -> isize {
        let Some(entry) = self.entries.get(fd as usize) else {
            return -9;
        };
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
        let Some(entry) = self.entries.get(fd as usize) else {
            return -9;
        };
        let endpoint = match &entry.kind {
            Kind::TcpSocket(Some(port)) | Kind::Listener(_, port) | Kind::Stream(_, _, port) => {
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
        let Some(entry) = self.entries.get(fd as usize) else {
            return -9;
        };
        let (receive, send) = match &entry.kind {
            Kind::Udp(socket) => socket.buffer_sizes(),
            Kind::TcpSocket(_) | Kind::Listener(..) | Kind::Stream(..) => {
                let sizes = TcpBufferSizes::default();
                (sizes.receive(), sizes.send())
            }
            _ => return -88,
        };
        let capacity = match (level, option) {
            (1, 7) => send,
            (1, 8) => receive,
            _ => return -92,
        };
        write_socket_option(
            space,
            address,
            length,
            &i32::try_from(capacity).unwrap().to_ne_bytes(),
        )
    }

    pub fn socket_option(
        &mut self,
        fd: i32,
        level: usize,
        option: usize,
        space: &VmSpace,
        value: usize,
        len: usize,
    ) -> isize {
        let Some(entry) = self.entries.get_mut(fd as usize) else {
            return -9;
        };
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
    pub fn dup_console(&mut self, fd: usize) -> i32 {
        self.insert(Kind::Console(fd), 0, 3)
    }

    pub fn console_target(&self, fd: i32) -> Option<usize> {
        match self.entries.get(fd as usize)?.kind {
            Kind::Console(target) => Some(target),
            _ => None,
        }
    }

    #[cfg(feature = "network")]
    pub fn is_udp(&self, fd: i32) -> bool {
        self.entries
            .get(fd as usize)
            .is_some_and(|entry| matches!(entry.kind, Kind::Udp(_)))
    }

    pub fn read(&mut self, space: &VmSpace, fd: i32, addr: usize, len: usize) -> isize {
        if fd == 0 {
            let Some(input) = self.stdin.as_mut() else {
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
            return match writer.write_fallible(&mut reader) {
                Ok(written) | Err((_, written)) if written != 0 => {
                    *input = &input[written..];
                    written as isize
                }
                Ok(_) => 0,
                Err(_) => -14,
            };
        }
        let Some(entry) = self.entries.get_mut(fd as usize) else {
            return -9;
        };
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
            Kind::Counter(counter) if len >= 8 => {
                if *counter == 0 {
                    return -11;
                }
                if writer.write_val(counter).is_err() {
                    return -14;
                }
                *counter = 0;
                8
            }
            #[cfg(feature = "network")]
            Kind::Stream(stream, ..) => {
                let mut buffer = alloc::vec![0; len.min(64 * 1024)];
                match stream.recv(&mut buffer) {
                    Ok(Some(received)) => {
                        let mut source = ostd::mm::VmReader::from(&buffer[..received]);
                        if writer.write_fallible(&mut source).is_ok() {
                            received as isize
                        } else {
                            -14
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

    #[cfg(feature = "network")]
    pub fn recvfrom(
        &self,
        space: &VmSpace,
        fd: i32,
        addr: usize,
        len: usize,
        flags: usize,
        source: [usize; 2],
    ) -> isize {
        let Some(entry) = self.entries.get(fd as usize) else {
            return -9;
        };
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

    fn insert(&mut self, kind: Kind, flags: usize, start: i32) -> i32 {
        self.entries
            .install(Entry::new(kind, flags), start as usize..self.limit as usize)
            .map_or(-24, |fd| fd as i32)
    }

    pub fn set_limit(&mut self, limit: i32) {
        self.limit = limit;
    }

    pub fn epoll(&mut self, flags: usize) -> i32 {
        self.insert(Kind::Epoll(BTreeMap::new()), flags, 3)
    }

    pub fn eventfd(&mut self, initial: u32, flags: usize) -> i32 {
        self.insert(Kind::Counter(u64::from(initial)), flags, 3)
    }

    pub fn pipe(table: &Mutex<Self>, space: &VmSpace, addr: usize, flags: usize) -> isize {
        // No published endpoints until copyout succeeds. Only the numbers
        // matter here, not the identity of any intervening occupant.
        loop {
            let preview = {
                let files = table.lock();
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
                Entry::new(Kind::PipeRead(bytes.clone()), flags),
                Entry::new(Kind::PipeWrite(bytes), flags),
            ];
            let mut files = table.lock();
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

    pub fn ctl(
        &mut self,
        epoll: i32,
        operation: usize,
        fd: i32,
        space: &VmSpace,
        addr: usize,
    ) -> isize {
        if fd == epoll {
            return -22;
        }
        if self.entries.get(fd as usize).is_none() {
            return -9;
        }
        let Some(poll) = self.entries.get_mut(epoll as usize) else {
            return -9;
        };
        let Kind::Epoll(events) = &mut poll.kind else {
            return -22;
        };
        match operation {
            1 | 3 => {
                if events.contains_key(&fd) == (operation == 1) {
                    return if operation == 1 { -17 } else { -2 };
                }
                let Ok(mut reader) = space.reader(addr, 12) else {
                    return -14;
                };
                let Ok(mask) = reader.read_val::<u32>() else {
                    return -14;
                };
                let Ok(data) = reader.read_val::<u64>() else {
                    return -14;
                };
                events.insert(fd, Event { events: mask, data });
                0
            }
            2 => {
                if events.remove(&fd).is_some() {
                    0
                } else {
                    -2
                }
            }
            _ => -22,
        }
    }

    // Retire the descriptor atomically with its epoll interests. Run the
    // final destructor outside the table lock, even on the last reference.
    pub fn close(table: &Mutex<Self>, fd: i32) -> isize {
        let mut files = table.lock();
        #[cfg(feature = "sqlite-ext2")]
        let reservation = if let Some(entry) = files.entries.get_mut(fd as usize)
            && let Kind::Sqlite(handle) = &entry.kind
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
            files = table.lock();
            let Some(entry) = files.entries.get_mut(fd as usize) else {
                drop(files);
                return -9;
            };
            if !entry.closing.as_ref().is_some_and(|t| Arc::ptr_eq(t, &ticket))
                || !matches!(&entry.kind, Kind::Sqlite(h) if Arc::ptr_eq(h, &pin))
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
        let Some(retired) = files.entries.remove(fd as usize) else {
            return -9;
        };
        for entry in files.entries.iter_mut() {
            if let Kind::Epoll(interests) = &mut entry.kind {
                interests.remove(&fd);
            }
        }
        drop(files);
        drop(retired);
        #[cfg(feature = "sqlite-ext2")]
        drop(reservation);
        0
    }

    pub fn flags(&mut self, fd: i32, command: usize, value: usize) -> isize {
        let Some(entry) = self.entries.get_mut(fd as usize) else {
            return -9;
        };
        match command {
            1 => isize::from(entry.cloexec),
            2 => {
                entry.cloexec = value & 1 != 0;
                0
            }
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

    pub fn write(
        &mut self,
        space: &VmSpace,
        fd: i32,
        addr: usize,
        len: usize,
        changes: &ReadinessNotifier,
    ) -> isize {
        let Some(entry) = self.entries.get_mut(fd as usize) else {
            return -9;
        };
        let Ok(mut reader) = space.reader(addr, len) else {
            return -14;
        };
        let result = match &mut entry.kind {
            Kind::Counter(counter) if len >= 8 => {
                let Ok(added) = reader.read_val::<u64>() else {
                    return -14;
                };
                if added == u64::MAX {
                    return -22;
                }
                let Some(total) = counter.checked_add(added).filter(|v| *v != u64::MAX) else {
                    return -11;
                };
                *counter = total;
                8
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
        if result > 0 && matches!(entry.kind, Kind::Counter(_) | Kind::PipeWrite(_)) {
            changes.notify();
        }
        result
    }

    pub fn notifiers(&self, epoll: i32) -> Vec<ReadinessSource> {
        let Some(Entry {
            kind: Kind::Epoll(interests),
            ..
        }) = self.entries.get(epoll as usize)
        else {
            return Vec::new();
        };
        interests
            .keys()
            .filter_map(|fd| self.readiness_source(*fd))
            .collect()
    }

    pub fn readiness_source(&self, fd: i32) -> Option<ReadinessSource> {
        match &self.entries.get(fd as usize)?.kind {
            #[cfg(feature = "network")]
            Kind::Listener(listener, _) => Some(listener.readiness_source()),
            #[cfg(feature = "network")]
            Kind::Stream(stream, ..) => Some(stream.readiness_source()),
            #[cfg(feature = "network")]
            Kind::Udp(socket) => Some(socket.readiness_source()),
            _ => None,
        }
    }

    pub fn blocking_io_source(&self, fd: i32) -> Option<ReadinessSource> {
        let entry = self.entries.get(fd as usize)?;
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

    pub fn readiness(&self, fd: i32) -> Option<(bool, bool)> {
        if (0..=2).contains(&fd) {
            return Some((fd == 0, fd != 0));
        }
        let entry = self.entries.get(fd as usize)?;
        Some(match &entry.kind {
            Kind::Console(target) => (*target == 0, *target != 0),
            Kind::Counter(value) => (*value > 0, *value < u64::MAX - 1),
            Kind::PipeRead(bytes) => (!bytes.lock().is_empty(), false),
            Kind::PipeWrite(bytes) => (false, bytes.lock().len() < PIPE_CAPACITY),
            #[cfg(feature = "network")]
            Kind::Listener(listener, _) => (listener.has_pending_connection(), false),
            #[cfg(feature = "network")]
            Kind::Stream(stream, ..) => stream.readiness(),
            #[cfg(feature = "network")]
            Kind::Udp(socket) => socket.readiness(),
            _ => (false, false),
        })
    }

    pub fn ready(&self, epoll: i32, space: &VmSpace, addr: usize, limit: usize) -> Option<isize> {
        let Some(entry) = self.entries.get(epoll as usize) else {
            return Some(-9);
        };
        let Kind::Epoll(interests) = &entry.kind else {
            return Some(-22);
        };
        let Ok(mut writer) = space.writer(addr, limit * 12) else {
            return Some(-14);
        };
        let mut written = 0;
        for (fd, interest) in interests {
            let Some(entry) = self.entries.get(*fd as usize) else {
                continue;
            };
            let observed = match &entry.kind {
                Kind::Counter(value) => {
                    u32::from(*value > 0) | if *value < u64::MAX - 1 { 4 } else { 0 }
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
                Kind::Listener(listener, _) => u32::from(listener.has_pending_connection()),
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
            if observed == 0 {
                continue;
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
