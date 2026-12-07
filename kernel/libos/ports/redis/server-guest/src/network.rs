// SPDX-License-Identifier: MPL-2.0
use aster_libos::net::{Ipv4Address, Ipv4Cidr, tcp::TcpIpv4Listener};
use wasmi::{Error, Linker};

use crate::{Client, FIRST_CLIENT_FD, Guest, LISTENER_FD, State, client_index};

const BADF: i32 = 8;
const AGAIN: i32 = 6;
const INVAL: i32 = 28;
const NOTSUP: i32 = 58;
const MFILE: i32 = 33;

pub fn close(caller: &mut Guest<'_, '_>, fd: i32) -> i32 {
    let state = caller.data_mut();
    if let Some((pipe, end)) = crate::pipe::get_mut(state, fd) {
        pipe.open[end] = false;
        return 0;
    }
    if fd == LISTENER_FD && state.reserved {
        state.listener = None;
        state.reserved = false;
        state.listener_flags = [false; 2];
        state.port = 0;
        return 0;
    }
    client_index(fd)
        .and_then(|idx| state.clients.get_mut(idx))
        .and_then(Option::take)
        .map_or(BADF, |_| 0)
}

pub fn install(linker: &mut Linker<State<'_>>) -> Result<(), Error> {
    const NET: &str = "redis_net";
    linker.func_wrap(
        NET,
        "pipe",
        |mut caller: Guest<'_, '_>, fds: i32| -> Result<i32, Error> {
            let state = caller.data_mut();
            if state.pipes.len() >= 8 {
                return Ok(-MFILE);
            }
            let fd = crate::pipe::FIRST + state.pipes.len() as i32 * 2;
            state.pipes.push(crate::pipe::Pipe::new());
            let mut pair = [0; 8];
            pair[..4].copy_from_slice(&fd.to_le_bytes());
            pair[4..].copy_from_slice(&(fd + 1).to_le_bytes());
            crate::save(&mut caller, fds, &pair)?;
            Ok(0)
        },
    )?;
    linker.func_wrap(NET, "socket", |mut caller: Guest<'_, '_>| {
        let state = caller.data_mut();
        if state.reserved {
            return -MFILE;
        }
        state.reserved = true;
        LISTENER_FD
    })?;
    linker.func_wrap(
        NET,
        "bind",
        |mut caller: Guest<'_, '_>, fd: i32, address: i32, port: i32| {
            let state = caller.data_mut();
            if fd != LISTENER_FD || !state.reserved {
                return -BADF;
            }
            if !(1..=65535).contains(&port) || state.listener.is_some() {
                return -INVAL;
            }
            let address = address as u32;
            let configured = u32::from_be_bytes([10, 0, 2, 15]);
            if address != 0 && address != configured {
                return -INVAL;
            }
            state.address = configured;
            state.port = port as u16;
            0
        },
    )?;
    linker.func_wrap(
        NET,
        "listen",
        |mut caller: Guest<'_, '_>, fd: i32, backlog: i32| {
            let state = caller.data_mut();
            if fd != LISTENER_FD || !state.reserved {
                return -BADF;
            }
            if state.port == 0 || backlog <= 0 || state.listener.is_some() {
                return -INVAL;
            }
            let [a, b, c, d] = state.address.to_be_bytes();
            let address = Ipv4Cidr::new(Ipv4Address::new(a, b, c, d), 24);
            let Ok(listener) = TcpIpv4Listener::bind(
                address,
                Ipv4Address::new(10, 0, 2, 2),
                state.port,
                backlog as usize,
            ) else {
                return -3;
            };
            state.listener = Some(listener);
            0
        },
    )?;
    linker.func_wrap(NET, "accept", |mut caller: Guest<'_, '_>, fd: i32| {
        let state = caller.data_mut();
        let Some(listener) = state.listener.as_ref().filter(|_| fd == LISTENER_FD) else {
            return -BADF;
        };
        let Some(idx) = state.clients.iter().position(Option::is_none) else {
            return -MFILE;
        };
        let Some((stream, peer)) = listener.accept_with_peer() else {
            return -AGAIN;
        };
        state.clients[idx] = Some(Client {
            stream,
            peer,
            flags: [false; 2],
        });
        idx as i32 + FIRST_CLIENT_FD
    })?;
    linker.func_wrap(
        NET,
        "endpoint",
        |caller: Guest<'_, '_>, fd: i32, peer: i32| -> i64 {
            let state = caller.data();
            if peer == 0 && (state.client(fd).is_some() || fd == LISTENER_FD && state.reserved) {
                return (i64::from(state.address) << 16) | i64::from(state.port);
            }
            let Some(client) = state.client(fd) else {
                return -i64::from(BADF);
            };
            match core::net::IpAddr::from(client.peer.addr) {
                core::net::IpAddr::V4(address) => {
                    (i64::from(u32::from_be_bytes(address.octets())) << 16)
                        | i64::from(client.peer.port)
                }
                _ => -i64::from(NOTSUP),
            }
        },
    )?;
    linker.func_wrap(NET, "close", |mut caller: Guest<'_, '_>, fd: i32| {
        -close(&mut caller, fd)
    })?;
    linker.func_wrap(
        NET,
        "flags",
        |mut caller: Guest<'_, '_>, fd: i32, operation: i32, value: i32| {
            let state = caller.data_mut();
            let flags = if let Some((pipe, end)) = crate::pipe::get_mut(state, fd) {
                &mut pipe.flags[end]
            } else if fd == LISTENER_FD && state.reserved {
                &mut state.listener_flags
            } else {
                let Some(client) = client_index(fd)
                    .and_then(|i| state.clients.get_mut(i))
                    .and_then(Option::as_mut)
                else {
                    return -BADF;
                };
                &mut client.flags
            };
            match operation {
                0 | 1 => i32::from(flags[operation as usize]),
                2 | 3 => {
                    flags[(operation - 2) as usize] = value != 0;
                    0
                }
                _ => -INVAL,
            }
        },
    )?;
    Ok(())
}
