// SPDX-License-Identifier: MPL-2.0
use alloc::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
    vec::Vec,
};

use aster_libos::net::{
    IpEndpoint, Ipv4Address, Ipv4Cidr, ReadinessNotifier, ReadinessSource,
    tcp::{TcpIpv4Listener, TcpStream},
};
use ostd::{
    mm::{FallibleVmRead, FallibleVmWrite, VmSpace},
    sync::Mutex,
};

pub const NONBLOCK: usize = 0x800;
pub const CLOEXEC: usize = 0x8_0000;
pub const OPEN_FLAGS: usize = NONBLOCK | CLOEXEC;
pub const FD_LIMIT: i32 = 1024;
const PIPE_CAPACITY: usize = 4096;

pub struct Files {
    entries: BTreeMap<i32, Entry>,
    limit: i32,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            limit: FD_LIMIT,
        }
    }
}

struct Entry {
    kind: Kind,
    nonblocking: bool,
    cloexec: bool,
}

enum Kind {
    Console(usize),
    TcpSocket(Option<u16>),
    Listener(TcpIpv4Listener),
    Stream(TcpStream, IpEndpoint),
    Counter(u64),
    PipeRead(Arc<Mutex<VecDeque<u8>>>),
    PipeWrite(Arc<Mutex<VecDeque<u8>>>),
    Epoll(BTreeMap<i32, Event>),
}

struct Event {
    events: u32,
    data: u64,
}

impl Files {
    pub fn socket(&mut self, flags: usize) -> i32 {
        self.insert(Kind::TcpSocket(None), flags, 3)
    }

    pub fn bind(&mut self, fd: i32, space: &VmSpace, address: usize, length: usize) -> isize {
        if length < 16 {
            return -22;
        }
        let Ok(mut reader) = space.reader(address, 16) else {
            return -14;
        };
        let Ok(family) = reader.read_val::<u16>() else {
            return -14;
        };
        let Ok(port) = reader.read_val::<[u8; 2]>() else {
            return -14;
        };
        let Ok(ip) = reader.read_val::<[u8; 4]>() else {
            return -14;
        };
        if family != 2 || (ip != [10, 0, 2, 15] && ip != [0; 4]) {
            return -99;
        }
        let Some(entry) = self.entries.get_mut(&fd) else {
            return -9;
        };
        let Kind::TcpSocket(bound) = &mut entry.kind else {
            return -22;
        };
        *bound = Some(u16::from_be_bytes(port));
        0
    }

    pub fn listen(&mut self, fd: i32, backlog: usize) -> isize {
        let Some(entry) = self.entries.get_mut(&fd) else {
            return -9;
        };
        let Kind::TcpSocket(Some(port)) = entry.kind else {
            return -22;
        };
        let local = Ipv4Cidr::new(Ipv4Address::new(10, 0, 2, 15), 24);
        let gateway = Ipv4Address::new(10, 0, 2, 2);
        let Ok(listener) = TcpIpv4Listener::bind(local, gateway, port, backlog.max(1)) else {
            return -98;
        };
        entry.kind = Kind::Listener(listener);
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
        if self.free_slots(3).next().is_none() {
            return -24;
        }
        let Some(entry) = self.entries.get(&fd) else {
            return -9;
        };
        let Kind::Listener(listener) = &entry.kind else {
            return -22;
        };
        let Some((stream, peer)) = listener.accept_with_peer() else {
            return -11;
        };
        if addr != 0 && Self::write_peer(space, peer, addr, addrlen).is_none() {
            return -14;
        }
        self.insert(Kind::Stream(stream, peer), flags, 3) as isize
    }

    pub fn peer(&self, fd: i32, space: &VmSpace, addr: usize, addrlen: usize) -> isize {
        let Some(entry) = self.entries.get(&fd) else {
            return -9;
        };
        let Kind::Stream(_, peer) = &entry.kind else {
            return -107;
        };
        if Self::write_peer(space, *peer, addr, addrlen).is_some() {
            0
        } else {
            -14
        }
    }

    pub fn socket_option(&self, fd: i32, level: usize, option: usize) -> isize {
        let Some(entry) = self.entries.get(&fd) else {
            return -9;
        };
        if !matches!(
            entry.kind,
            Kind::TcpSocket(_) | Kind::Listener(_) | Kind::Stream(_, _)
        ) {
            return -88;
        }
        if matches!((level, option), (1, 2 | 9 | 13 | 15) | (6, 1)) {
            0
        } else {
            -92
        }
    }

    pub fn dup_console(&mut self, fd: usize) -> i32 {
        self.insert(Kind::Console(fd), 0, 3)
    }

    pub fn console_target(&self, fd: i32) -> Option<usize> {
        match self.entries.get(&fd)?.kind {
            Kind::Console(target) => Some(target),
            _ => None,
        }
    }

    pub fn read(&mut self, space: &VmSpace, fd: i32, addr: usize, len: usize) -> isize {
        let Some(entry) = self.entries.get_mut(&fd) else {
            return -9;
        };
        let Ok(mut writer) = space.writer(addr, len) else {
            return -14;
        };
        match &mut entry.kind {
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
            Kind::Stream(stream, _) => {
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

    fn insert(&mut self, kind: Kind, flags: usize, start: i32) -> i32 {
        let Some(fd) = self.free_slots(start).next() else {
            return -24;
        };
        self.insert_at(fd, kind, flags);
        fd
    }

    fn free_slots(&self, start: i32) -> impl Iterator<Item = i32> + '_ {
        (start..self.limit).filter(|fd| !self.entries.contains_key(fd))
    }

    fn insert_at(&mut self, fd: i32, kind: Kind, flags: usize) {
        self.entries.insert(
            fd,
            Entry {
                kind,
                nonblocking: flags & NONBLOCK != 0,
                cloexec: flags & CLOEXEC != 0,
            },
        );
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

    pub fn pipe(&mut self, space: &VmSpace, addr: usize, flags: usize) -> isize {
        let (read, write) = {
            let mut slots = self.free_slots(3);
            let (Some(read), Some(write)) = (slots.next(), slots.next()) else {
                return -24;
            };
            (read, write)
        };
        let Ok(mut writer) = space.writer(addr, 8) else {
            return -14;
        };
        if writer.write_val(&[read, write]).is_err() {
            return -14;
        }
        let bytes = Arc::new(Mutex::new(VecDeque::new()));
        self.insert_at(read, Kind::PipeRead(bytes.clone()), flags);
        self.insert_at(write, Kind::PipeWrite(bytes), flags);
        0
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
        if !self.entries.contains_key(&fd) {
            return -9;
        }
        let Some(poll) = self.entries.get_mut(&epoll) else {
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

    pub fn close(&mut self, fd: i32) -> isize {
        if self.entries.remove(&fd).is_none() {
            return -9;
        }
        for entry in self.entries.values_mut() {
            if let Kind::Epoll(interests) = &mut entry.kind {
                interests.remove(&fd);
            }
        }
        0
    }

    pub fn flags(&mut self, fd: i32, command: usize, value: usize) -> isize {
        let Some(entry) = self.entries.get_mut(&fd) else {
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
        let Some(entry) = self.entries.get_mut(&fd) else {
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
            Kind::Stream(stream, _) => {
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
        changes.notify();
        result
    }

    pub fn notifiers(&self, epoll: i32) -> Vec<ReadinessSource> {
        let Some(Entry {
            kind: Kind::Epoll(interests),
            ..
        }) = self.entries.get(&epoll)
        else {
            return Vec::new();
        };
        interests
            .keys()
            .filter_map(|fd| match &self.entries.get(fd)?.kind {
                Kind::Listener(listener) => Some(listener.readiness_source()),
                Kind::Stream(stream, _) => Some(stream.readiness_source()),
                _ => None,
            })
            .collect()
    }

    pub fn ready(&self, epoll: i32, space: &VmSpace, addr: usize, limit: usize) -> Option<isize> {
        let Some(entry) = self.entries.get(&epoll) else {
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
            let Some(entry) = self.entries.get(fd) else {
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
                Kind::Listener(listener) => u32::from(listener.has_pending_connection()),
                Kind::Stream(stream, _) => {
                    let (read, write) = stream.readiness();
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
