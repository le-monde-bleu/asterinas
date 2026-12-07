// SPDX-License-Identifier: MPL-2.0

//! The console and clock imports required by the upstream benchmark.

use aster_libos::{console, files::writable::FileSystem, time::monotonic};
use wasmi::{Caller, Extern, Linker, Memory};

use super::host::Host;

const WASI: &str = "wasi_snapshot_preview1";
const BAD_FD: i32 = 8;
const FAULT: i32 = 21;
const IO: i32 = 29;
const NOT_CAPABLE: i32 = 76;
const MAX_WRITE: usize = 64 * 1024;
const DEFAULT_FUEL: u64 = 80_000_000_000;
const MAX_FUEL: u64 = 50_000_000_000_000;
const MIB: usize = 1024 * 1024;

type Guest<'a, 'fs, F> = Caller<'a, Host<'fs, F>>;

pub(super) fn scale() -> Result<i32, wasmi::Error> {
    let command_line = &ostd::boot::boot_info().kernel_cmdline;
    match command_line
        .split_ascii_whitespace()
        .find_map(|arg| arg.strip_prefix("libos.sqlite_scale="))
    {
        None => Ok(1),
        Some(value) => value
            .parse()
            .ok()
            .filter(|size| (1..=1000).contains(size))
            .ok_or_else(|| wasmi::Error::new("libos.sqlite_scale must be 1 through 1000")),
    }
}

pub(super) fn cache_pages() -> Result<Option<i32>, wasmi::Error> {
    ostd::boot::boot_info()
        .kernel_cmdline
        .split_ascii_whitespace()
        .take_while(|arg| *arg != "--")
        .find_map(|arg| arg.strip_prefix("libos.sqlite_cache_pages="))
        .map(|value| {
            value
                .parse()
                .ok()
                .filter(|&pages| pages > 0)
                .ok_or_else(|| wasmi::Error::new("libos.sqlite_cache_pages must be a positive i32"))
        })
        .transpose()
}

pub(super) fn fuel() -> Result<u64, wasmi::Error> {
    let command_line = &ostd::boot::boot_info().kernel_cmdline;
    match command_line
        .split_ascii_whitespace()
        .find_map(|arg| arg.strip_prefix("libos.sqlite_fuel="))
    {
        None => Ok(DEFAULT_FUEL),
        Some(value) => value
            .parse()
            .ok()
            .filter(|fuel| (1..=MAX_FUEL).contains(fuel))
            .ok_or_else(|| {
                wasmi::Error::new(alloc::format!(
                    "libos.sqlite_fuel must be 1 through {MAX_FUEL}"
                ))
            }),
    }
}

pub(super) fn file_limit() -> Result<usize, wasmi::Error> {
    let command_line = &ostd::boot::boot_info().kernel_cmdline;
    match command_line
        .split_ascii_whitespace()
        .find_map(|arg| arg.strip_prefix("libos.sqlite_file_mib="))
    {
        None => Ok(128 * MIB),
        Some(value) => value
            .parse::<usize>()
            .ok()
            .filter(|mib| (1..=1024).contains(mib))
            .map(|mib| mib * MIB)
            .ok_or_else(|| wasmi::Error::new("libos.sqlite_file_mib must be 1 through 1024")),
    }
}

pub(super) fn link<'fs, F: FileSystem + 'static>(
    linker: &mut Linker<Host<'fs, F>>,
) -> Result<(), wasmi::Error> {
    let start = monotonic();
    linker.func_wrap("env", "elapsed_microseconds", move || {
        monotonic().saturating_sub(start).as_micros() as i64
    })?;
    linker.func_wrap(WASI, "fd_write", write::<F>)?;
    linker.func_wrap(WASI, "fd_fdstat_get", fdstat::<F>)?;
    linker.func_wrap(WASI, "fd_fdstat_set_flags", |_: i32, _: i32| BAD_FD)?;
    linker.func_wrap(WASI, "fd_close", |_: i32| BAD_FD)?;
    linker.func_wrap(WASI, "fd_prestat_get", |_: i32, _: i32| BAD_FD)?;
    linker.func_wrap(WASI, "fd_prestat_dir_name", |_: i32, _: i32, _: i32| BAD_FD)?;
    linker.func_wrap(WASI, "fd_read", |_: i32, _: i32, _: i32, _: i32| BAD_FD)?;
    linker.func_wrap(WASI, "fd_seek", |_: i32, _: i64, _: i32, _: i32| BAD_FD)?;
    linker.func_wrap(WASI, "path_unlink_file", |_: i32, _: i32, _: i32| {
        NOT_CAPABLE
    })?;
    linker.func_wrap(
        WASI,
        "path_open",
        |_: i32, _: i32, _: i32, _: i32, _: i32, _: i64, _: i64, _: i32, _: i32| NOT_CAPABLE,
    )?;
    linker.func_wrap(
        WASI,
        "proc_exit",
        |status: i32| -> Result<(), wasmi::Error> { Err(wasmi::Error::i32_exit(status)) },
    )?;
    Ok(())
}

fn memory<F: FileSystem>(caller: &Guest<'_, '_, F>) -> Result<Memory, i32> {
    caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or(FAULT)
}

fn fdstat<F: FileSystem>(mut caller: Guest<'_, '_, F>, fd: i32, result: i32) -> i32 {
    if !matches!(fd, 1 | 2) {
        return BAD_FD;
    }
    let mut stat = [0; 24];
    stat[0] = 2; // Character device.
    stat[8..16].copy_from_slice(&(1_u64 << 6).to_le_bytes()); // FD_WRITE.
    match memory(&caller).and_then(|mem| {
        mem.write(&mut caller, result as u32 as usize, &stat)
            .map_err(|_| FAULT)
    }) {
        Ok(()) => 0,
        Err(code) => code,
    }
}

fn write<F: FileSystem>(
    mut caller: Guest<'_, '_, F>,
    fd: i32,
    vectors: i32,
    count: i32,
    written: i32,
) -> i32 {
    fn vector<'a>(bytes: &'a [u8], entry: &[u8]) -> Result<&'a [u8], i32> {
        let address = u32::from_le_bytes(entry[..4].try_into().map_err(|_| FAULT)?) as usize;
        let length = u32::from_le_bytes(entry[4..].try_into().map_err(|_| FAULT)?) as usize;
        let end = address.checked_add(length).ok_or(FAULT)?;
        bytes.get(address..end).ok_or(FAULT)
    }

    fn emit<F: FileSystem>(
        caller: &mut Guest<'_, '_, F>,
        fd: i32,
        vectors: usize,
        count: usize,
        written: usize,
    ) -> Result<(), i32> {
        if !matches!(fd, 1 | 2) {
            return Err(BAD_FD);
        }
        if count > MAX_WRITE / 8 {
            return Err(FAULT);
        }
        let memory = memory(caller)?;
        let bytes = memory.data(&*caller);
        let end = vectors.checked_add(count * 8).ok_or(FAULT)?;
        let table = bytes.get(vectors..end).ok_or(FAULT)?;
        let written_end = written.checked_add(4).ok_or(FAULT)?;
        bytes.get(written..written_end).ok_or(FAULT)?;
        let total = table.chunks_exact(8).try_fold(0, |total, entry| {
            let length = vector(bytes, entry)?.len();
            if length > MAX_WRITE - total {
                return Err(FAULT);
            }
            Ok(total + length)
        })?;
        for entry in table.chunks_exact(8) {
            console::write(vector(bytes, entry)?).map_err(|_| IO)?;
        }
        memory
            .write(caller, written, &(total as u32).to_le_bytes())
            .map_err(|_| FAULT)
    }
    emit(
        &mut caller,
        fd,
        vectors as u32 as usize,
        count as u32 as usize,
        written as u32 as usize,
    )
    .err()
    .unwrap_or(0)
}
