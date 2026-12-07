// SPDX-License-Identifier: MPL-2.0
use alloc::vec::Vec;
use core::time::Duration;

use aster_libos::{net::tcp::TcpError, time::monotonic};
use wasmi::{Error, Linker};

use crate::{Guest, LISTENER_FD, State, load, memory, network, rdb, save};

const BADF: i32 = 8;
const AGAIN: i32 = 6;
const CONNRESET: i32 = 15;
const INVAL: i32 = 28;
const NOTSUP: i32 = 58;
const PIPE: i32 = 64;
const NOTCAPABLE: i32 = 76;
const DIRECTORY: u8 = 3;
const REGULAR_FILE: u8 = 4;
const RIGHT_FD_READ: u64 = 1 << 1;
const RIGHT_FD_WRITE: u64 = 1 << 6;
const RIGHT_PATH_OPEN: u64 = 1 << 13;
const RIGHT_FD_FILESTAT_GET: u64 = 1 << 21;
const SNAPSHOT_RIGHTS: u64 = RIGHT_FD_READ | RIGHT_FD_FILESTAT_GET;
const ROOT_NAME: &[u8] = b"/";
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

fn put(c: &mut Guest<'_, '_>, ptr: i32, number: u32) -> Result<(), Error> {
    save(c, ptr, &number.to_le_bytes())
}
fn get(c: &Guest<'_, '_>, ptr: i32) -> Result<u32, Error> {
    load(c, ptr).map(u32::from_le_bytes)
}
fn now() -> u64 {
    monotonic().as_nanos() as u64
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
    mut c: Guest<'_, '_>,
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
        let result = if state.files.is_open(fd) {
            if write {
                return Ok(BADF);
            }
            if state.files.rights() & RIGHT_FD_READ == 0 {
                return Ok(NOTCAPABLE);
            }
            state.files.read(chunk)
        } else if let Some((pipe, end)) = crate::pipe::get_mut(state, fd) {
            if end != usize::from(write) {
                return Ok(BADF);
            }
            if write && !pipe.open[0] {
                return Ok(PIPE);
            }
            let n = if write {
                pipe.write(chunk)
            } else {
                pipe.read(chunk)
            };
            if n != 0 || !write && !pipe.open[1] {
                Ok(n)
            } else {
                Err(AGAIN)
            }
        } else {
            match fd {
                1 | 2 if write => {
                    for bytes in chunk.split_inclusive(|byte| *byte == b'\n') {
                        if let Ok(text) = core::str::from_utf8(bytes) {
                            ostd::early_print!("{}", text);
                        }
                    }
                    Ok(chunk.len())
                }
                0 if !write => Ok(0),
                _ => match state.client(fd) {
                    Some(client) => {
                        let transferred = if write {
                            client.stream.send(chunk)
                        } else {
                            client.stream.recv(chunk)
                        };
                        match transferred {
                            Ok(Some(n)) => Ok(n),
                            Ok(None) => Err(AGAIN),
                            Err(TcpError::ConnectionReset) => Err(CONNRESET),
                            Err(_) => Err(PIPE),
                        }
                    }
                    None => return Ok(BADF),
                },
            }
        };
        let used = match result {
            Ok(n) => n,
            Err(_) if total != 0 => break,
            Err(errno) => return Ok(errno),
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

fn poll(
    mut c: Guest<'_, '_>,
    input: i32,
    output: i32,
    count: i32,
    result: i32,
) -> Result<i32, Error> {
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
        if sub.fd == LISTENER_FD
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

fn fd_fdstat_get(mut c: Guest<'_, '_>, fd: i32, ptr: i32) -> Result<i32, Error> {
    let mut stat = [0; 24];
    let state = c.data();
    stat[0] = match fd {
        0..=2 => 2,
        _ if crate::pipe::get(state, fd).is_some() => 2,
        LISTENER_FD if state.reserved => 6,
        _ if state.client(fd).is_some() => 6,
        _ if state.files.directory(fd) => DIRECTORY,
        _ if state.files.is_open(fd) => REGULAR_FILE,
        _ => return Ok(BADF),
    };
    match stat[0] {
        DIRECTORY => {
            stat[8..16].copy_from_slice(&RIGHT_PATH_OPEN.to_le_bytes());
            stat[16..24].copy_from_slice(&SNAPSHOT_RIGHTS.to_le_bytes());
        }
        REGULAR_FILE => stat[8..16].copy_from_slice(&state.files.rights().to_le_bytes()),
        _ => {}
    }
    if state.client(fd).is_some_and(|s| s.flags[1]) {
        stat[2] = 4;
    }
    save(&mut c, ptr, &stat)?;
    Ok(0)
}

fn fd_filestat_get(mut c: Guest<'_, '_>, fd: i32, ptr: i32) -> Result<i32, Error> {
    if !c.data().files.is_open(fd) {
        return Ok(BADF);
    }
    if c.data().files.rights() & RIGHT_FD_FILESTAT_GET == 0 {
        return Ok(NOTCAPABLE);
    }
    let size = match c.data_mut().files.size() {
        Ok(size) => size,
        Err(errno) => return Ok(errno),
    };
    let mut stat = [0; 64];
    stat[16] = REGULAR_FILE;
    stat[24..32].copy_from_slice(&1u64.to_le_bytes());
    stat[32..40].copy_from_slice(&size.to_le_bytes());
    save(&mut c, ptr, &stat)?;
    Ok(0)
}

fn path_open(
    mut c: Guest<'_, '_>,
    fd: i32,
    (path, len): (i32, i32),
    (flags, fdflags): (i32, i32),
    (rights, inheriting): (i64, i64),
    out: i32,
) -> Result<i32, Error> {
    if !c.data().files.directory(fd) {
        return Ok(BADF);
    }
    if flags != 0 || fdflags != 0 || rights as u64 & RIGHT_FD_WRITE != 0 {
        return Ok(NOTSUP);
    }
    if rights as u64 & !SNAPSHOT_RIGHTS != 0 || inheriting as u64 & !SNAPSHOT_RIGHTS != 0 {
        return Ok(NOTCAPABLE);
    }
    let start = path as u32 as usize;
    let range = start..start.saturating_add(len as u32 as usize);
    let mem = memory(&c)?;
    let (bytes, state) = mem.data_and_store_mut(&mut c);
    let out_start = out as u32 as usize;
    if bytes.get(out_start..out_start.saturating_add(4)).is_none() {
        return Err(Error::new("invalid guest write"));
    }
    let path = bytes
        .get(range)
        .ok_or_else(|| Error::new("invalid RDB path"))?;
    let opened = match state.files.open(fd, path, rights as u64) {
        Ok(opened) => opened,
        Err(errno) => return Ok(errno),
    };
    put(&mut c, out, opened as u32)?;
    Ok(0)
}

pub fn install(linker: &mut Linker<State<'_>>) -> Result<(), Error> {
    const W: &str = "wasi_snapshot_preview1";
    linker.func_wrap(
        W,
        "args_sizes_get",
        |mut c: Guest<'_, '_>, n: i32, size: i32| -> Result<i32, Error> {
            put(&mut c, n, ARGS.len() as u32)?;
            put(&mut c, size, ARGS.iter().map(|arg| arg.len() as u32).sum())?;
            Ok(0)
        },
    )?;
    linker.func_wrap(
        W,
        "args_get",
        |mut c: Guest<'_, '_>, ptr: i32, buf: i32| -> Result<i32, Error> {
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
        |mut c: Guest<'_, '_>, n: i32, size: i32| -> Result<i32, Error> {
            put(&mut c, n, 0)?;
            put(&mut c, size, 0)?;
            Ok(0)
        },
    )?;
    linker.func_wrap(W, "environ_get", |_: i32, _: i32| 0i32)?;
    linker.func_wrap(
        W,
        "clock_time_get",
        |mut c: Guest<'_, '_>, id: i32, _: i64, ptr: i32| -> Result<i32, Error> {
            save(&mut c, ptr, &clock(id as u32).to_le_bytes())?;
            Ok(0)
        },
    )?;
    linker.func_wrap(W, "fd_close", |mut c: Guest<'_, '_>, fd: i32| {
        if c.data_mut().files.close(fd) {
            0
        } else {
            network::close(&mut c, fd)
        }
    })?;
    linker.func_wrap(W, "fd_fdstat_get", fd_fdstat_get)?;
    linker.func_wrap(W, "fd_fdstat_set_flags", |_: i32, _: i32| NOTSUP)?;
    linker.func_wrap(W, "fd_filestat_get", fd_filestat_get)?;
    linker.func_wrap(W, "fd_filestat_set_size", |_: i32, _: i64| BADF)?;
    linker.func_wrap(
        W,
        "fd_prestat_get",
        |mut c: Guest<'_, '_>, fd: i32, ptr: i32| -> Result<i32, Error> {
            if !c.data().files.directory(fd) {
                return Ok(BADF);
            }
            let mut prestat = [0; 8];
            prestat[4..].copy_from_slice(&(ROOT_NAME.len() as u32).to_le_bytes());
            save(&mut c, ptr, &prestat)?;
            Ok(0)
        },
    )?;
    linker.func_wrap(
        W,
        "fd_prestat_dir_name",
        |mut c: Guest<'_, '_>, fd: i32, ptr: i32, len: i32| -> Result<i32, Error> {
            if !c.data().files.directory(fd) {
                return Ok(BADF);
            }
            if len < ROOT_NAME.len() as i32 {
                return Ok(INVAL);
            }
            save(&mut c, ptr, ROOT_NAME)?;
            Ok(0)
        },
    )?;
    linker.func_wrap(
        W,
        "fd_read",
        |c: Guest<'_, '_>, fd: i32, i: i32, n: i32, o: i32| io(c, fd, i, n, o, false),
    )?;
    linker.func_wrap(
        W,
        "fd_write",
        |c: Guest<'_, '_>, fd: i32, i: i32, n: i32, o: i32| io(c, fd, i, n, o, true),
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
        |c: Guest<'_, '_>,
         fd: i32,
         _: i32,
         path: i32,
         len: i32,
         flags: i32,
         rights: i64,
         inheriting: i64,
         fdflags: i32,
         out: i32| {
            path_open(
                c,
                fd,
                (path, len),
                (flags, fdflags),
                (rights, inheriting),
                out,
            )
        },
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
        |mut c: Guest<'_, '_>, fd: i32, i: i32, n: i32, flags: i32, o: i32, of: i32| {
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
        |c: Guest<'_, '_>, fd: i32, i: i32, n: i32, flags: i32, o: i32| {
            if flags != 0 {
                return Ok(NOTSUP);
            }
            io(c, fd, i, n, o, true)
        },
    )?;
    linker.func_wrap(
        W,
        "sock_shutdown",
        |c: Guest<'_, '_>, fd: i32, flags: i32| {
            let Some(client) = c.data().client(fd) else {
                return BADF;
            };
            if flags == 2 && client.stream.shutdown_send().is_ok() {
                0
            } else {
                NOTSUP
            }
        },
    )?;
    Ok(())
}
