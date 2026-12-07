// SPDX-License-Identifier: MPL-2.0
use alloc::vec::Vec;
use core::time::Duration;

use aster_libos::net::tcp::TcpError;
use ostd::timer::Jiffies;
use wasmi::{Error, Linker};

use crate::{Guest, State, load, memory, network, save};

const BADF: i32 = 8;
const INVAL: i32 = 28;
const NOTSUP: i32 = 58;
const ARGS: &[&[u8]] = &[
    b"redis-server\0",
    b"--bind\0",
    b"10.0.2.15\0",
    b"--save\0",
    b"\0",
    b"--appendonly\0",
    b"no\0",
    b"--io-threads\0",
    b"1\0",
    b"--daemonize\0",
    b"no\0",
    b"--protected-mode\0",
    b"no\0",
    b"--maxclients\0",
    b"128\0",
];
const REALTIME_BASE: u64 = 1_796_601_600_000_000_000;

fn put(c: &mut Guest<'_>, ptr: i32, number: u32) -> Result<(), Error> {
    save(c, ptr, &number.to_le_bytes())
}
fn get(c: &Guest<'_>, ptr: i32) -> Result<u32, Error> {
    load(c, ptr).map(u32::from_le_bytes)
}
fn now() -> u64 {
    Jiffies::elapsed().as_duration().as_nanos() as u64
}
fn clock(id: u32) -> u64 {
    if id == 0 {
        REALTIME_BASE + now()
    } else {
        now()
    }
}
fn advance(ptr: i32, offset: u32) -> Result<i32, Error> {
    (ptr as u32)
        .checked_add(offset)
        .map(|result| result as i32)
        .ok_or_else(|| Error::new("guest address overflow"))
}

fn io(
    mut c: Guest<'_>,
    fd: i32,
    iov: i32,
    count: i32,
    out: i32,
    write: bool,
) -> Result<i32, Error> {
    if !(0..=1024).contains(&count) {
        return Ok(INVAL);
    }
    let mut total = 0u32;
    for index in 0..count as u32 {
        let entry = advance(iov, index * 8)?;
        let begin = get(&c, entry)? as usize;
        let len = get(&c, advance(entry, 4)?)? as usize;
        let end = begin
            .checked_add(len)
            .ok_or_else(|| Error::new("iov overflow"))?;
        let mem = memory(&c)?;
        let (bytes, state) = mem.data_and_store_mut(&mut c);
        let chunk = bytes
            .get_mut(begin..end)
            .ok_or_else(|| Error::new("invalid iov"))?;
        if chunk.is_empty() {
            continue;
        }
        let result = if let Some((pipe, end)) = crate::pipe::get_mut(state, fd) {
            if end != usize::from(write) {
                return Ok(BADF);
            }
            if write && !pipe.open[0] {
                return Ok(64);
            }
            let n = if write {
                pipe.write(chunk)
            } else {
                pipe.read(chunk)
            };
            if n != 0 || !write && !pipe.open[1] {
                Ok(Some(n))
            } else {
                Ok(None)
            }
        } else {
            match fd {
                1 | 2 if write => {
                    for bytes in chunk.split_inclusive(|byte| *byte == b'\n') {
                        if let Ok(text) = core::str::from_utf8(bytes) {
                            ostd::early_print!("{}", text);
                        }
                    }
                    Ok(Some(chunk.len()))
                }
                0 if !write => Ok(Some(0)),
                _ => match state.client(fd) {
                    Some(client) if write => client.stream.send(chunk),
                    Some(client) => client.stream.recv(chunk),
                    None => return Ok(BADF),
                },
            }
        };
        let used = match result {
            Ok(Some(n)) => n,
            Ok(None) | Err(_) if total != 0 => break,
            Ok(None) => return Ok(6),
            Err(TcpError::ConnectionReset) => return Ok(15),
            Err(_) => return Ok(64),
        };
        total = total
            .checked_add(used as u32)
            .ok_or_else(|| Error::new("io count overflow"))?;
        if used < len {
            break;
        }
    }
    put(&mut c, out, total)?;
    Ok(0)
}

struct Subscription {
    user: [u8; 8],
    kind: u8,
    fd: i32,
    time: u64,
}

fn poll(mut c: Guest<'_>, input: i32, output: i32, count: i32, result: i32) -> Result<i32, Error> {
    if !(1..=1024).contains(&count) {
        return Ok(INVAL);
    }
    let mut subs = Vec::with_capacity(count as usize);
    for i in 0..count as u32 {
        let raw = load::<48>(&c, advance(input, 48 * i)?)?;
        let mut user = [0; 8];
        user.copy_from_slice(&raw[..8]);
        let kind = raw[8];
        let fd = i32::from_le_bytes(raw[16..20].try_into().unwrap());
        let time = if kind == 0 {
            let id = fd as u32;
            let timeout = u64::from_le_bytes(raw[24..32].try_into().unwrap());
            if raw[40] & 1 == 1 {
                timeout.saturating_sub(if id == 0 { REALTIME_BASE } else { 0 })
            } else {
                now().saturating_add(timeout)
            }
        } else {
            if !matches!(kind, 1 | 2) {
                return Ok(INVAL);
            }
            u64::MAX
        };
        subs.push(Subscription {
            user,
            kind,
            fd,
            time,
        });
    }
    let deadline = subs
        .iter()
        .map(|sub| sub.time)
        .min()
        .unwrap()
        .min(now().saturating_add(1_000_000_000));
    let state = c.data();
    let ready = |sub: &Subscription| -> Option<u16> {
        if sub.kind == 0 {
            return (now() >= sub.time).then_some(0);
        }
        if sub.fd == 3
            && sub.kind == 1
            && let Some(listener) = state.listener.as_ref()
        {
            return listener.has_pending_connection().then_some(0);
        }
        if let Some((pipe, end)) = crate::pipe::get(state, sub.fd) {
            if end == 0 && sub.kind == 1 {
                return (pipe.readable() || !pipe.open[1]).then_some(0);
            }
            return Some(BADF as u16);
        }
        let Some(client) = state.client(sub.fd) else {
            return Some(BADF as u16);
        };
        let (read, write) = client.stream.readiness();
        (if sub.kind == 1 { read } else { write }).then_some(0)
    };
    let any = || subs.iter().any(|sub| ready(sub).is_some()).then_some(());
    if any().is_none()
        && let Some(listener) = state.listener.as_ref()
    {
        let streams: Vec<_> = subs
            .iter()
            .filter_map(|sub| state.client(sub.fd))
            .map(|client| &client.stream)
            .collect();
        listener.wait_until_events(&streams, Duration::from_nanos(deadline), any);
    }
    let events: Vec<_> = subs
        .iter()
        .filter_map(|sub| ready(sub).map(|err| (sub, err)))
        .collect();
    for (index, (sub, err)) in events.iter().enumerate() {
        let mut event = [0; 32];
        event[..8].copy_from_slice(&sub.user);
        event[8..10].copy_from_slice(&err.to_le_bytes());
        event[10] = sub.kind;
        save(&mut c, advance(output, 32 * index as u32)?, &event)?;
    }
    put(&mut c, result, events.len() as u32)?;
    Ok(0)
}

pub fn install(linker: &mut Linker<State>) -> Result<(), Error> {
    const W: &str = "wasi_snapshot_preview1";
    linker.func_wrap(
        W,
        "args_sizes_get",
        |mut c: Guest<'_>, n: i32, size: i32| -> Result<i32, Error> {
            put(&mut c, n, ARGS.len() as u32)?;
            put(&mut c, size, ARGS.iter().map(|arg| arg.len() as u32).sum())?;
            Ok(0)
        },
    )?;
    linker.func_wrap(
        W,
        "args_get",
        |mut c: Guest<'_>, ptr: i32, buf: i32| -> Result<i32, Error> {
            let mut offset = 0;
            for (idx, arg) in ARGS.iter().enumerate() {
                let address = advance(buf, offset)?;
                put(&mut c, advance(ptr, idx as u32 * 4)?, address as u32)?;
                save(&mut c, address, arg)?;
                offset += arg.len() as u32;
            }
            Ok(0)
        },
    )?;
    linker.func_wrap(
        W,
        "environ_sizes_get",
        |mut c: Guest<'_>, n: i32, size: i32| -> Result<i32, Error> {
            put(&mut c, n, 0)?;
            put(&mut c, size, 0)?;
            Ok(0)
        },
    )?;
    linker.func_wrap(W, "environ_get", |_: i32, _: i32| 0i32)?;
    linker.func_wrap(
        W,
        "clock_time_get",
        |mut c: Guest<'_>, id: i32, _: i64, ptr: i32| -> Result<i32, Error> {
            save(&mut c, ptr, &clock(id as u32).to_le_bytes())?;
            Ok(0)
        },
    )?;
    linker.func_wrap(W, "fd_close", |mut c: Guest<'_>, fd: i32| {
        network::close(&mut c, fd)
    })?;
    linker.func_wrap(
        W,
        "fd_fdstat_get",
        |mut c: Guest<'_>, fd: i32, ptr: i32| -> Result<i32, Error> {
            let mut stat = [0; 24];
            let state = c.data();
            stat[0] = match fd {
                0..=2 => 2,
                _ if crate::pipe::get(state, fd).is_some() => 2,
                3 if state.reserved => 6,
                _ if state.client(fd).is_some() => 6,
                _ => return Ok(BADF),
            };
            if state.client(fd).is_some_and(|s| s.flags[1]) {
                stat[2] = 4;
            }
            save(&mut c, ptr, &stat)?;
            Ok(0)
        },
    )?;
    linker.func_wrap(W, "fd_fdstat_set_flags", |_: i32, _: i32| NOTSUP)?;
    linker.func_wrap(W, "fd_filestat_get", |_: i32, _: i32| BADF)?;
    linker.func_wrap(W, "fd_filestat_set_size", |_: i32, _: i64| BADF)?;
    linker.func_wrap(W, "fd_prestat_get", |_: i32, _: i32| BADF)?;
    linker.func_wrap(W, "fd_prestat_dir_name", |_: i32, _: i32, _: i32| BADF)?;
    linker.func_wrap(
        W,
        "fd_read",
        |c: Guest<'_>, fd: i32, i: i32, n: i32, o: i32| io(c, fd, i, n, o, false),
    )?;
    linker.func_wrap(
        W,
        "fd_write",
        |c: Guest<'_>, fd: i32, i: i32, n: i32, o: i32| io(c, fd, i, n, o, true),
    )?;
    linker.func_wrap(W, "fd_readdir", |_: i32, _: i32, _: i32, _: i64, _: i32| {
        BADF
    })?;
    linker.func_wrap(W, "fd_renumber", |_: i32, _: i32| BADF)?;
    linker.func_wrap(W, "fd_seek", |_: i32, _: i64, _: i32, _: i32| 70i32)?;
    linker.func_wrap(W, "fd_sync", |_: i32| BADF)?;
    linker.func_wrap(W, "path_create_directory", |_: i32, _: i32, _: i32| BADF)?;
    linker.func_wrap(
        W,
        "path_filestat_get",
        |_: i32, _: i32, _: i32, _: i32, _: i32| BADF,
    )?;
    linker.func_wrap(
        W,
        "path_open",
        |_: i32, _: i32, _: i32, _: i32, _: i32, _: i64, _: i64, _: i32, _: i32| BADF,
    )?;
    linker.func_wrap(
        W,
        "path_rename",
        |_: i32, _: i32, _: i32, _: i32, _: i32, _: i32| BADF,
    )?;
    linker.func_wrap(W, "path_unlink_file", |_: i32, _: i32, _: i32| BADF)?;
    linker.func_wrap(W, "poll_oneoff", poll)?;
    linker.func_wrap(W, "proc_exit", |status: i32| -> Result<(), Error> {
        Err(Error::i32_exit(status))
    })?;
    linker.func_wrap(
        W,
        "sock_recv",
        |mut c: Guest<'_>, fd: i32, i: i32, n: i32, flags: i32, o: i32, of: i32| {
            if flags != 0 {
                return Ok(NOTSUP);
            }
            save(&mut c, of, &[0, 0])?;
            io(c, fd, i, n, o, false)
        },
    )?;
    linker.func_wrap(
        W,
        "sock_send",
        |c: Guest<'_>, fd: i32, i: i32, n: i32, flags: i32, o: i32| {
            if flags != 0 {
                return Ok(NOTSUP);
            }
            io(c, fd, i, n, o, true)
        },
    )?;
    linker.func_wrap(W, "sock_shutdown", |c: Guest<'_>, fd: i32, flags: i32| {
        let Some(client) = c.data().client(fd) else {
            return BADF;
        };
        if flags == 2 && client.stream.shutdown_send().is_ok() {
            0
        } else {
            NOTSUP
        }
    })?;
    Ok(())
}
