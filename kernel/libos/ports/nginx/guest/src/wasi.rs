// SPDX-License-Identifier: MPL-2.0

use alloc::{format, string::String};
use core::ops::Range;

use aster_libos::{files::ramfs::Error as FsError, time::monotonic};
use wasmi::{Error, Linker};

use crate::{Guest, Handle, State, memory};

const BADF: i32 = 8;
const EXIST: i32 = 20;
const INVAL: i32 = 28;
const IO: i32 = 29;
const ISDIR: i32 = 31;
const MFILE: i32 = 33;
const NOENT: i32 = 44;
const NOTDIR: i32 = 54;
const NOTSUP: i32 = 58;
const NOTCAPABLE: i32 = 76;

const ROOT_FD: i32 = 3;
const FIRST_FILE: i32 = ROOT_FD + 1;
const FILE_LIMIT: usize = 64;
const _: () = assert!(FIRST_FILE + FILE_LIMIT as i32 <= crate::network::LISTENER_FD);
const NONBLOCK: i32 = 4;
const READ: u64 = 1 << 1;
const SEEK: u64 = 1 << 2;
const WRITE: u64 = 1 << 6;
const FILESTAT_SET_SIZE: u64 = 1 << 22;
const FILE_RIGHTS: u64 = READ | SEEK | WRITE | (1 << 5) | (1 << 21) | FILESTAT_SET_SIZE;
const DIRECTORY_RIGHTS: u64 = (1 << 9) | (1 << 10) | (1 << 13) | (1 << 18);
const REALTIME_BASE: u64 = 1_796_601_600_000_000_000;
const ARGS: &[&[u8]] = &[b"nginx\0", b"-e\0", b"stderr\0", b"-c\0", b"/nginx.conf\0"];

fn range(address: i32, len: usize) -> Result<Range<usize>, Error> {
    let start = address as u32 as usize;
    let end = start
        .checked_add(len)
        .ok_or_else(|| Error::new("guest address overflow"))?;
    Ok(start..end)
}

fn read<const SIZE: usize>(caller: &Guest<'_, '_>, address: i32) -> Result<[u8; SIZE], Error> {
    let mut bytes = [0; SIZE];
    memory(caller)?
        .read(caller, address as u32 as usize, &mut bytes)
        .map_err(|_| Error::new("invalid guest read"))?;
    Ok(bytes)
}

fn write(caller: &mut Guest<'_, '_>, address: i32, bytes: &[u8]) -> Result<i32, Error> {
    memory(caller)?
        .write(caller, address as u32 as usize, bytes)
        .map_err(|_| Error::new("invalid guest write"))?;
    Ok(0)
}

fn offset(address: i32, offset: u32) -> Result<i32, Error> {
    (address as u32)
        .checked_add(offset)
        .map(|value| value as i32)
        .ok_or_else(|| Error::new("guest address overflow"))
}

fn file_index(fd: i32) -> Option<usize> {
    usize::try_from(fd.checked_sub(FIRST_FILE)?).ok()
}

fn file_error(error: FsError) -> i32 {
    match error {
        FsError::NotFound => NOENT,
        FsError::AlreadyExists => EXIST,
        FsError::NotDirectory => NOTDIR,
        FsError::NotFile => ISDIR,
        _ => IO,
    }
}

fn guest_path(caller: &Guest<'_, '_>, address: i32, len: i32) -> Result<Option<String>, Error> {
    let bytes = memory(caller)?.data(caller);
    let path = bytes
        .get(range(address, len as u32 as usize)?)
        .ok_or_else(|| Error::new("invalid guest path"))?;
    let Ok(path) = core::str::from_utf8(path) else {
        return Ok(None);
    };
    let path = path.trim_start_matches("./").trim_end_matches('/');
    if path.is_empty() || path == "." {
        return Ok(Some(String::from("/")));
    }
    if path.len() > 4096
        || path.contains('\0')
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Ok(None);
    }
    Ok(Some(format!("/{path}")))
}

fn io(
    mut c: Guest<'_, '_>,
    fd: i32,
    iov: i32,
    count: i32,
    at: Option<usize>,
    result: i32,
    writing: bool,
) -> Result<i32, Error> {
    if !(0..=128).contains(&count) {
        return Ok(INVAL);
    }
    let mut total = 0u32;
    for index in 0..count as u32 {
        let iov = read::<8>(&c, offset(iov, index * 8)?)?;
        let start = i32::from_le_bytes(iov[..4].try_into().unwrap());
        let size = u32::from_le_bytes(iov[4..].try_into().unwrap()) as usize;
        let (bytes, state) = memory(&c)?.data_and_store_mut(&mut c);
        let transfer = bytes
            .get_mut(range(start, size)?)
            .ok_or_else(|| Error::new("invalid I/O buffer"))?;
        let used = match fd {
            1 | 2 if writing => {
                ostd::early_print!("{}", String::from_utf8_lossy(transfer));
                size
            }
            0 if !writing => 0,
            _ => {
                let Some(handle) = file_index(fd)
                    .and_then(|index| state.files.get_mut(index))
                    .and_then(Option::as_mut)
                else {
                    return Ok(BADF);
                };
                let required = if writing { WRITE } else { READ };
                if handle.rights & required == 0 {
                    return Ok(NOTCAPABLE);
                }
                let Some(position) =
                    at.map_or(Some(handle.cursor), |at| at.checked_add(total as usize))
                else {
                    return Ok(INVAL);
                };
                let used = if writing {
                    if let Err(error) = handle.file.write_at(position, transfer) {
                        return Ok(file_error(error));
                    }
                    size
                } else {
                    handle.file.read_at(position, transfer)
                };
                if at.is_none() {
                    handle.cursor = position + used;
                }
                used
            }
        };
        total = total
            .checked_add(used as u32)
            .ok_or_else(|| Error::new("I/O count overflow"))?;
        if used < size {
            break;
        }
    }
    write(&mut c, result, &total.to_le_bytes())
}

fn open(
    mut c: Guest<'_, '_>,
    fd: i32,
    _: i32,
    path: i32,
    len: i32,
    flags: i32,
    rights: i64,
    _: i64,
    fdflags: i32,
    result: i32,
) -> Result<i32, Error> {
    if fd != ROOT_FD {
        return Ok(BADF);
    }
    if flags & !0b1101 != 0 || fdflags & !NONBLOCK != 0 {
        return Ok(NOTSUP);
    }
    let Some(path) = guest_path(&c, path, len)? else {
        return Ok(INVAL);
    };
    let rights = rights as u64;
    if flags & 0b1001 != 0 && rights & WRITE == 0 {
        return Ok(NOTCAPABLE);
    }
    let state = c.data_mut();
    if path == "/" || state.directories.contains(&path) {
        return Ok(ISDIR);
    }
    let slot = state
        .files
        .iter()
        .position(Option::is_none)
        .unwrap_or(state.files.len());
    if slot >= FILE_LIMIT {
        return Ok(MFILE);
    }
    let mut file = match state.ramfs.open(&path) {
        Ok(_) if flags & 0b0101 == 0b0101 => return Ok(EXIST),
        Err(FsError::NotFound) if flags & 1 != 0 => match state.ramfs.create(&path) {
            Ok(file) => file,
            Err(error) => return Ok(file_error(error)),
        },
        Ok(file) => file,
        Err(error) => return Ok(file_error(error)),
    };
    if flags & 8 != 0
        && let Err(error) = file.set_len(0)
    {
        return Ok(file_error(error));
    }
    let handle = Some(Handle {
        file,
        cursor: 0,
        rights: rights & FILE_RIGHTS,
        flags: fdflags as u16,
    });
    if slot == state.files.len() {
        state.files.push(handle);
    } else {
        state.files[slot] = handle;
    }
    write(&mut c, result, &(FIRST_FILE + slot as i32).to_le_bytes())
}

fn stat(c: &mut Guest<'_, '_>, out: i32, directory: bool, size: usize) -> Result<i32, Error> {
    let mut raw = [0; 64];
    raw[16] = if directory { 3 } else { 4 };
    raw[24..32].copy_from_slice(&1u64.to_le_bytes());
    raw[32..40].copy_from_slice(&(size as u64).to_le_bytes());
    write(c, out, &raw)
}

pub(crate) fn install(linker: &mut Linker<State<'_>>) -> Result<(), Error> {
    const W: &str = "wasi_snapshot_preview1";
    linker.func_wrap(W, "args_sizes_get", |mut c: Guest<'_, '_>, n, bytes| {
        write(&mut c, n, &(ARGS.len() as u32).to_le_bytes())?;
        let size = ARGS.iter().map(|arg| arg.len() as u32).sum::<u32>();
        write(&mut c, bytes, &size.to_le_bytes())
    })?;
    linker.func_wrap(W, "args_get", |mut c: Guest<'_, '_>, argv, start: i32| {
        let mut arg = start;
        for (index, entry) in ARGS.iter().enumerate() {
            write(&mut c, offset(argv, index as u32 * 4)?, &arg.to_le_bytes())?;
            write(&mut c, arg, entry)?;
            arg = offset(arg, entry.len() as u32)?;
        }
        Ok::<i32, Error>(0)
    })?;
    linker.func_wrap(W, "environ_sizes_get", |mut c: Guest<'_, '_>, n, bytes| {
        write(&mut c, n, &[0; 4])?;
        write(&mut c, bytes, &[0; 4])
    })?;
    linker.func_wrap(W, "environ_get", |_: i32, _: i32| 0i32)?;
    linker.func_wrap(W, "proc_exit", |code: i32| -> Result<(), Error> {
        Err(Error::new(format!("NGINX exit status {code}")))
    })?;
    linker.func_wrap(
        W,
        "clock_time_get",
        |mut c: Guest<'_, '_>, clock: i32, _: i64, out| {
            let now = monotonic().as_nanos() as u64;
            let time = match clock {
                0 => REALTIME_BASE.saturating_add(now),
                1 => now,
                _ => return Ok(INVAL),
            };
            write(&mut c, out, &time.to_le_bytes())
        },
    )?;
    linker.func_wrap(W, "fd_prestat_get", |mut c: Guest<'_, '_>, fd: i32, out| {
        if fd != ROOT_FD {
            return Ok(BADF);
        }
        write(&mut c, out, &[0, 0, 0, 0, 1, 0, 0, 0])
    })?;
    linker.func_wrap(
        W,
        "fd_prestat_dir_name",
        |mut c: Guest<'_, '_>, fd: i32, out, len: i32| {
            if fd != ROOT_FD || len != 1 {
                return Ok(BADF);
            }
            write(&mut c, out, b"/")
        },
    )?;
    linker.func_wrap(W, "fd_close", |mut c: Guest<'_, '_>, fd| {
        file_index(fd)
            .and_then(|index| c.data_mut().files.get_mut(index))
            .and_then(Option::take)
            .map_or(BADF, |_| 0)
    })?;
    linker.func_wrap(W, "fd_fdstat_get", |mut c: Guest<'_, '_>, fd, out| {
        let mut raw = [0; 24];
        let rights = match fd {
            0..=2 => {
                raw[0] = 2;
                if fd == 0 { READ } else { WRITE }
            }
            ROOT_FD => {
                raw[0] = 3;
                raw[16..].copy_from_slice(&(FILE_RIGHTS | DIRECTORY_RIGHTS).to_le_bytes());
                DIRECTORY_RIGHTS
            }
            _ => {
                let Some(handle) = file_index(fd)
                    .and_then(|index| c.data().files.get(index))
                    .and_then(Option::as_ref)
                else {
                    return Ok(BADF);
                };
                raw[0] = 4;
                raw[2..4].copy_from_slice(&handle.flags.to_le_bytes());
                handle.rights
            }
        };
        raw[8..16].copy_from_slice(&rights.to_le_bytes());
        write(&mut c, out, &raw)
    })?;
    linker.func_wrap(
        W,
        "fd_filestat_get",
        |mut c: Guest<'_, '_>, fd: i32, out| {
            if fd == ROOT_FD {
                return stat(&mut c, out, true, 0);
            }
            let Some(handle) = file_index(fd)
                .and_then(|index| c.data().files.get(index))
                .and_then(Option::as_ref)
            else {
                return Ok(BADF);
            };
            let size = handle.file.size();
            stat(&mut c, out, false, size)
        },
    )?;
    linker.func_wrap(W, "path_open", open)?;
    linker.func_wrap(
        W,
        "path_filestat_get",
        |mut c: Guest<'_, '_>, fd: i32, _: i32, ptr, len, out| {
            if fd != ROOT_FD {
                return Ok(BADF);
            }
            let Some(path) = guest_path(&c, ptr, len)? else {
                return Ok(INVAL);
            };
            if path == "/" || c.data().directories.contains(&path) {
                return stat(&mut c, out, true, 0);
            }
            let size = match c.data().ramfs.open(&path) {
                Ok(file) => file.size(),
                Err(error) => return Ok(file_error(error)),
            };
            stat(&mut c, out, false, size)
        },
    )?;
    linker.func_wrap(
        W,
        "path_create_directory",
        |mut c: Guest<'_, '_>, fd: i32, ptr, len| {
            if fd != ROOT_FD {
                return Ok(BADF);
            }
            let Some(path) = guest_path(&c, ptr, len)? else {
                return Ok(INVAL);
            };
            let state = c.data_mut();
            match state.ramfs.create_dir(&path) {
                Ok(()) => {
                    state.directories.push(path);
                    Ok(0)
                }
                Err(error) => Ok(file_error(error)),
            }
        },
    )?;
    linker.func_wrap(W, "fd_read", |c: Guest<'_, '_>, fd, iov, count, out| {
        io(c, fd, iov, count, None, out, false)
    })?;
    linker.func_wrap(W, "fd_write", |c: Guest<'_, '_>, fd, iov, count, out| {
        io(c, fd, iov, count, None, out, true)
    })?;
    linker.func_wrap(
        W,
        "fd_pread",
        |c: Guest<'_, '_>, fd, iov, count, position: i64, out| match usize::try_from(position) {
            Ok(position) => io(c, fd, iov, count, Some(position), out, false),
            Err(_) => Ok(INVAL),
        },
    )?;
    linker.func_wrap(
        W,
        "fd_pwrite",
        |c: Guest<'_, '_>, fd, iov, count, position: i64, out| match usize::try_from(position) {
            Ok(position) => io(c, fd, iov, count, Some(position), out, true),
            Err(_) => Ok(INVAL),
        },
    )?;
    linker.func_wrap(
        W,
        "fd_filestat_set_size",
        |mut c: Guest<'_, '_>, fd, size: i64| {
            let Some(handle) = file_index(fd)
                .and_then(|index| c.data_mut().files.get_mut(index))
                .and_then(Option::as_mut)
            else {
                return BADF;
            };
            if handle.rights & FILESTAT_SET_SIZE == 0 {
                return NOTCAPABLE;
            }
            let Ok(size) = usize::try_from(size) else {
                return INVAL;
            };
            handle.file.set_len(size).err().map_or(0, file_error)
        },
    )?;
    linker.func_wrap(W, "sched_yield", || {
        ostd::task::Task::yield_now();
        0i32
    })?;
    linker.func_wrap(W, "fd_advise", |_: i32, _: i64, _: i64, _: i32| NOTSUP)?;
    linker.func_wrap(W, "fd_fdstat_set_flags", |_: i32, _: i32| NOTSUP)?;
    linker.func_wrap(W, "fd_readdir", |_: i32, _: i32, _: i32, _: i64, _: i32| {
        NOTSUP
    })?;
    linker.func_wrap(
        W,
        "path_filestat_set_times",
        |_: i32, _: i32, _: i32, _: i32, _: i64, _: i64, _: i32| NOTSUP,
    )?;
    linker.func_wrap(
        W,
        "path_readlink",
        |_: i32, _: i32, _: i32, _: i32, _: i32, _: i32| NOTSUP,
    )?;
    linker.func_wrap(
        W,
        "path_rename",
        |_: i32, _: i32, _: i32, _: i32, _: i32, _: i32| NOTSUP,
    )?;
    linker.func_wrap(
        W,
        "path_unlink_file",
        |c: Guest<'_, '_>, fd: i32, ptr, len| {
            if fd != ROOT_FD {
                return Ok(BADF);
            }
            let Some(path) = guest_path(&c, ptr, len)? else {
                return Ok(INVAL);
            };
            Ok(c.data()
                .ramfs
                .remove_file(&path)
                .err()
                .map_or(0, file_error))
        },
    )?;
    linker.func_wrap(W, "poll_oneoff", |_: i32, _: i32, _: i32, _: i32| NOTSUP)?;
    linker.func_wrap(
        W,
        "fd_seek",
        |mut c: Guest<'_, '_>, fd, delta: i64, whence, out| {
            let Some(handle) = file_index(fd)
                .and_then(|index| c.data_mut().files.get_mut(index))
                .and_then(Option::as_mut)
            else {
                return Ok(BADF);
            };
            if handle.rights & SEEK == 0 {
                return Ok(NOTCAPABLE);
            }
            let base = match whence {
                0 => 0,
                1 => handle.cursor,
                2 => handle.file.size(),
                _ => return Ok(INVAL),
            };
            let Some(position) = base.checked_add_signed(delta as isize) else {
                return Ok(INVAL);
            };
            handle.cursor = position;
            write(&mut c, out, &(position as u64).to_le_bytes())
        },
    )?;
    Ok(())
}
