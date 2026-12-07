// SPDX-License-Identifier: MPL-2.0

use alloc::vec::Vec;
use core::{array, num::NonZeroUsize, time::Duration};

use aster_libos::{
    net::{
        IpEndpoint, Ipv4Address, Ipv4Cidr,
        tcp::{TcpBufferSizes, TcpError, TcpIpv4Listener, TcpStream},
    },
    time::monotonic,
};
use wasmi::{Error, Linker};

use crate::{Guest, State, memory};

pub(super) const LISTENER_FD: i32 = 512;
const FIRST_CLIENT: i32 = LISTENER_FD + 1;
const CLIENT_COUNT: usize = 128;
const LOCAL: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
const GATEWAY: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);
const BUFFERS: TcpBufferSizes = TcpBufferSizes::new(
    NonZeroUsize::new(16 * 1024).unwrap(),
    NonZeroUsize::new(32 * 1024).unwrap(),
)
.unwrap();

const AGAIN: i32 = 6;
const BADF: i32 = 8;
const CONNRESET: i32 = 15;
const INVAL: i32 = 28;
const MFILE: i32 = 33;
const PIPE: i32 = 64;
const POLLIN: i16 = 1;
const POLLOUT: i16 = 2;
const POLLNVAL: i16 = 0x4000;

struct Client {
    stream: TcpStream,
    peer: IpEndpoint,
}

pub(crate) struct Network {
    reserved: bool,
    port: u16,
    listener: Option<TcpIpv4Listener>,
    backlog: i32,
    clients: [Option<Client>; CLIENT_COUNT],
}

impl Network {
    pub(crate) fn new() -> Self {
        Self {
            reserved: false,
            port: 0,
            listener: None,
            backlog: 0,
            clients: array::from_fn(|_| None),
        }
    }

    fn client(&self, fd: i32) -> Option<&Client> {
        self.clients.get(client_index(fd)?)?.as_ref()
    }

    fn events(&self, fd: i32, requested: i16) -> i16 {
        if fd < 0 {
            return 0;
        }
        let (read, write) = if fd == LISTENER_FD {
            let Some(listener) = &self.listener else {
                return POLLNVAL;
            };
            (listener.has_pending_connection(), false)
        } else {
            let Some(client) = self.client(fd) else {
                return POLLNVAL;
            };
            client.stream.readiness()
        };
        let available = (POLLIN * i16::from(read)) | (POLLOUT * i16::from(write));
        available & requested
    }
}

fn client_index(fd: i32) -> Option<usize> {
    usize::try_from(fd.checked_sub(FIRST_CLIENT)?).ok()
}

fn io(
    mut caller: Guest<'_, '_>,
    fd: i32,
    address: i32,
    len: i32,
    write: bool,
) -> Result<i32, Error> {
    let start = address as u32 as usize;
    let limit = start
        .checked_add(len as u32 as usize)
        .ok_or_else(|| Error::new("socket buffer range overflow"))?;
    let (bytes, state) = memory(&caller)?.data_and_store_mut(&mut caller);
    let chunk = bytes
        .get_mut(start..limit)
        .ok_or_else(|| Error::new("invalid socket buffer"))?;
    let Some(client) = state.network.client(fd) else {
        return Ok(-BADF);
    };
    let result = if write {
        client.stream.send(chunk)
    } else {
        client.stream.recv(chunk)
    };
    Ok(match result {
        Ok(Some(used)) => used as i32,
        Ok(None) => -AGAIN,
        Err(TcpError::ConnectionReset) => -CONNRESET,
        Err(_) => -PIPE,
    })
}

fn poll(mut caller: Guest<'_, '_>, ptr: i32, count: i32, timeout: i32) -> Result<i32, Error> {
    const ENTRY_SIZE: usize = 8;
    if !(0..=CLIENT_COUNT as i32 + 1).contains(&count) {
        return Ok(-INVAL);
    }
    let start = ptr as u32 as usize;
    let end = start
        .checked_add(count as usize * ENTRY_SIZE)
        .ok_or_else(|| Error::new("poll table range overflow"))?;
    let (bytes, state) = memory(&caller)?.data_and_store_mut(&mut caller);
    let table = bytes
        .get_mut(start..end)
        .ok_or_else(|| Error::new("invalid poll table"))?;
    let mut interests = Vec::with_capacity(count as usize);
    for entry in table.chunks_exact(ENTRY_SIZE) {
        let fd = i32::from_le_bytes(entry[..4].try_into().unwrap());
        let events = i16::from_le_bytes(entry[4..6].try_into().unwrap());
        interests.push((fd, events));
    }

    let network = &state.network;
    let timeout = (timeout >= 0).then(|| Duration::from_millis(timeout as u64));
    let absolute = timeout.map(|timeout| monotonic().saturating_add(timeout));
    let any_ready = || {
        interests
            .iter()
            .any(|&(fd, events)| network.events(fd, events) != 0)
            .then_some(())
    };
    if let Some(listener) = &network.listener {
        let streams: Vec<_> = interests
            .iter()
            .filter_map(|&(fd, _)| network.client(fd).map(|client| &client.stream))
            .collect();
        while any_ready().is_none() {
            let now = monotonic();
            if absolute.is_some_and(|deadline| deadline <= now) {
                break;
            }
            let deadline = absolute.unwrap_or_else(|| now.saturating_add(Duration::from_secs(1)));
            listener.wait_until_events(&streams, deadline, any_ready);
        }
    }

    let mut ready = 0;
    for (entry, (fd, requested)) in table.chunks_exact_mut(ENTRY_SIZE).zip(interests) {
        let events = network.events(fd, requested);
        entry[6..].copy_from_slice(&events.to_le_bytes());
        ready += i32::from(events != 0);
    }
    Ok(ready)
}

pub(crate) fn install(linker: &mut Linker<State<'_>>) -> Result<(), Error> {
    const ABI: &str = "nginx_net";
    linker.func_wrap(ABI, "socket_fd_base", || LISTENER_FD)?;
    linker.func_wrap(ABI, "socket_fd_limit", || {
        FIRST_CLIENT + CLIENT_COUNT as i32
    })?;
    linker.func_wrap(ABI, "socket", |mut c: Guest<'_, '_>| {
        let net = &mut c.data_mut().network;
        if net.reserved {
            return -MFILE;
        }
        net.reserved = true;
        LISTENER_FD
    })?;
    linker.func_wrap(
        ABI,
        "bind",
        |mut c: Guest<'_, '_>, fd: i32, addr: u32, port: u32| {
            let net = &mut c.data_mut().network;
            if fd != LISTENER_FD || !net.reserved {
                return -BADF;
            }
            if net.listener.is_some()
                || !matches!(addr, 0 | 0x0a00020f)
                || !(1..=65535).contains(&port)
            {
                return -INVAL;
            }
            net.port = port as u16;
            0
        },
    )?;
    linker.func_wrap(
        ABI,
        "listen",
        |mut c: Guest<'_, '_>, fd: i32, backlog: i32| {
            let net = &mut c.data_mut().network;
            if fd != LISTENER_FD || !net.reserved {
                return -BADF;
            }
            if net.port == 0 || backlog <= 0 {
                return -INVAL;
            }
            if net.listener.is_some() {
                return if net.backlog == backlog { 0 } else { -INVAL };
            }
            let address = Ipv4Cidr::new(LOCAL, 24);
            let Ok(listener) = TcpIpv4Listener::bind_with_buffers(
                address,
                GATEWAY,
                net.port,
                backlog as usize,
                BUFFERS,
            ) else {
                return -INVAL;
            };
            net.listener = Some(listener);
            net.backlog = backlog;
            0
        },
    )?;
    linker.func_wrap(ABI, "accept", |mut c: Guest<'_, '_>, fd: i32| {
        let net = &mut c.data_mut().network;
        let Some(listener) = net.listener.as_ref().filter(|_| fd == LISTENER_FD) else {
            return -BADF;
        };
        let Some(index) = net.clients.iter().position(Option::is_none) else {
            return -MFILE;
        };
        let Some((stream, peer)) = listener.accept_with_peer() else {
            return -AGAIN;
        };
        net.clients[index] = Some(Client { stream, peer });
        FIRST_CLIENT + index as i32
    })?;
    linker.func_wrap(
        ABI,
        "endpoint",
        |c: Guest<'_, '_>, fd: i32, peer: i32| -> i64 {
            let net = &c.data().network;
            let endpoint = if peer == 0
                && (net.client(fd).is_some() || fd == LISTENER_FD && net.listener.is_some())
            {
                IpEndpoint::new(LOCAL.into(), net.port)
            } else if let Some(client) = net.client(fd).filter(|_| peer != 0) {
                client.peer
            } else {
                return -i64::from(BADF);
            };
            match core::net::IpAddr::from(endpoint.addr) {
                core::net::IpAddr::V4(addr) => {
                    (i64::from(u32::from_be_bytes(addr.octets())) << 16) | i64::from(endpoint.port)
                }
                _ => -i64::from(INVAL),
            }
        },
    )?;
    linker.func_wrap(ABI, "close", |mut c: Guest<'_, '_>, fd: i32| {
        let net = &mut c.data_mut().network;
        if fd == LISTENER_FD && net.reserved {
            net.listener = None;
            net.backlog = 0;
            net.reserved = false;
            net.port = 0;
            return 0;
        }
        client_index(fd)
            .and_then(|index| net.clients.get_mut(index))
            .and_then(Option::take)
            .map_or(-BADF, |_| 0)
    })?;
    linker.func_wrap(ABI, "valid", |c: Guest<'_, '_>, fd: i32| {
        let net = &c.data().network;
        i32::from(net.client(fd).is_some() || fd == LISTENER_FD && net.reserved)
    })?;
    linker.func_wrap(ABI, "shutdown_send", |c: Guest<'_, '_>, fd: i32| {
        c.data().network.client(fd).map_or(-BADF, |client| {
            client.stream.shutdown_send().map_or(-PIPE, |_| 0)
        })
    })?;
    linker.func_wrap(ABI, "recv", |c: Guest<'_, '_>, fd, address, len| {
        io(c, fd, address, len, false)
    })?;
    linker.func_wrap(ABI, "send", |c: Guest<'_, '_>, fd, address, len| {
        io(c, fd, address, len, true)
    })?;
    linker.func_wrap(ABI, "poll", poll)?;
    Ok(())
}
