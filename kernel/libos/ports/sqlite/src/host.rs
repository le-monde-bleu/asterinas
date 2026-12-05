// SPDX-License-Identifier: MPL-2.0

use alloc::{vec, vec::Vec};

use aster_libos::files::writable::{Error, File, FileSystem};
use wasmi::{Caller, Extern, Linker, Memory};

const FAILED: i32 = -1;
const NOT_FOUND: i32 = -2;
const MAX_HANDLES: usize = 8;
const MAX_TRANSFER: usize = 64 * 1024;
const MAX_FILE_SIZE: usize = if cfg!(feature = "speedtest") {
    128 * 1024 * 1024
} else {
    16 * 1024 * 1024
};
const DATABASE_ID: i32 = 1;
const JOURNAL_ID: i32 = 2;

pub(super) struct Host<'a, F: FileSystem + 'a> {
    filesystem: &'a F,
    files: Vec<Option<Handle<F::File<'a>>>>,
    journal_written_with_database_open: bool,
    database_written: bool,
    interrupt_database_write: bool,
    journal_synced: bool,
    interrupted: bool,
}

struct Handle<F> {
    path: i32,
    file: F,
}

impl<'a, F: FileSystem> Host<'a, F> {
    pub(super) fn new(filesystem: &'a F) -> Self {
        Self {
            filesystem,
            files: Vec::new(),
            journal_written_with_database_open: false,
            database_written: false,
            interrupt_database_write: false,
            journal_synced: false,
            interrupted: false,
        }
    }

    pub(super) fn is_closed(&self) -> bool {
        self.files.iter().all(Option::is_none)
    }

    pub(super) fn journal_written_with_database_open(&self) -> bool {
        self.journal_written_with_database_open
    }

    pub(super) fn reset_database_write(&mut self) {
        self.database_written = false;
    }

    pub(super) fn database_written(&self) -> bool {
        self.database_written
    }

    pub(super) fn arm_interruption(&mut self) {
        self.journal_synced = false;
        self.interrupt_database_write = true;
    }

    pub(super) fn interrupted(&self) -> bool {
        self.interrupted
    }

    fn open(&mut self, id: i32, create: i32) -> Result<i32, i32> {
        let path = path(id).ok_or(FAILED)?;
        let index = self
            .files
            .iter()
            .position(Option::is_none)
            .unwrap_or(self.files.len());
        if index == MAX_HANDLES {
            return Err(FAILED);
        }
        let file = match self.filesystem.open(path) {
            Err(Error::NotFound) if create == 1 => self.filesystem.create(path),
            result => result,
        }
        .map_err(encode_error)?;
        let handle = Some(Handle { path: id, file });
        if index == self.files.len() {
            self.files.push(handle);
        } else {
            self.files[index] = handle;
        }
        Ok(index as i32)
    }

    fn handle(&mut self, handle: i32) -> Result<&mut Handle<F::File<'a>>, i32> {
        self.files
            .get_mut(handle as usize)
            .and_then(Option::as_mut)
            .ok_or(FAILED)
    }

    fn close(&mut self, handle: i32) -> Result<i32, i32> {
        let slot = self.files.get_mut(handle as usize).ok_or(FAILED)?;
        slot.take().ok_or(FAILED)?;
        Ok(0)
    }

    fn delete(&self, id: i32) -> Result<i32, i32> {
        self.filesystem
            .remove(path(id).ok_or(FAILED)?)
            .map_err(encode_error)?;
        Ok(0)
    }
}

fn path(id: i32) -> Option<&'static str> {
    match id {
        DATABASE_ID => Some(super::DATABASE),
        JOURNAL_ID => Some(super::JOURNAL),
        _ => None,
    }
}

fn encode_error(error: Error) -> i32 {
    if error == Error::NotFound {
        NOT_FOUND
    } else {
        FAILED
    }
}

fn code(result: Result<i32, i32>) -> i32 {
    result.unwrap_or_else(core::convert::identity)
}

fn memory<F: FileSystem>(caller: &Caller<'_, Host<'_, F>>) -> Result<Memory, i32> {
    caller
        .get_export("memory")
        .and_then(Extern::into_memory)
        .ok_or(FAILED)
}

fn transfer(offset: i32, ptr: i32, size: i32) -> Result<(usize, usize, usize), i32> {
    let offset = usize::try_from(offset).map_err(|_| FAILED)?;
    let ptr = usize::try_from(ptr).map_err(|_| FAILED)?;
    let size = usize::try_from(size)
        .ok()
        .filter(|&size| size <= MAX_TRANSFER)
        .ok_or(FAILED)?;
    Ok((offset, ptr, size))
}

pub(super) fn add_imports<'a, F: FileSystem + 'static>(
    linker: &mut Linker<Host<'a, F>>,
) -> Result<(), wasmi::Error> {
    linker.func_wrap(
        "env",
        "file_open",
        |mut caller: Caller<'_, Host<'a, F>>, id: i32, create: i32| {
            code(caller.data_mut().open(id, create))
        },
    )?;
    linker.func_wrap(
        "env",
        "file_close",
        |mut caller: Caller<'_, Host<'a, F>>, id: i32| code(caller.data_mut().close(id)),
    )?;
    linker.func_wrap(
        "env",
        "file_delete",
        |caller: Caller<'_, Host<'a, F>>, id: i32| code(caller.data().delete(id)),
    )?;
    linker.func_wrap(
        "env",
        "file_size",
        |mut caller: Caller<'_, Host<'a, F>>, id: i32| {
            code((|| {
                let size = caller
                    .data_mut()
                    .handle(id)?
                    .file
                    .size()
                    .map_err(encode_error)?;
                i32::try_from(size).map_err(|_| FAILED)
            })())
        },
    )?;
    linker.func_wrap(
        "env",
        "file_sync",
        |mut caller: Caller<'_, Host<'a, F>>, id: i32| {
            code((|| {
                let host = caller.data_mut();
                let handle = host.handle(id)?;
                handle.file.sync().map_err(encode_error)?;
                if handle.path == JOURNAL_ID {
                    host.journal_synced = true;
                }
                Ok(0)
            })())
        },
    )?;
    linker.func_wrap("env", "file_read", read::<F>)?;
    linker.func_wrap("env", "file_write", write::<F>)?;
    linker.func_wrap(
        "env",
        "file_set_len",
        |mut caller: Caller<'_, Host<'a, F>>, id: i32, size: i32| {
            code((|| {
                let size = usize::try_from(size)
                    .ok()
                    .filter(|&size| size <= MAX_FILE_SIZE)
                    .ok_or(FAILED)?;
                caller
                    .data_mut()
                    .handle(id)?
                    .file
                    .set_len(size)
                    .map_err(encode_error)?;
                Ok(0)
            })())
        },
    )?;
    Ok(())
}

fn read<F: FileSystem>(
    mut caller: Caller<'_, Host<'_, F>>,
    handle: i32,
    offset: i32,
    ptr: i32,
    size: i32,
) -> i32 {
    code((|| {
        let (offset, ptr, size) = transfer(offset, ptr, size)?;
        let memory = memory(&caller)?;
        let mut buffer = vec![0; size];
        let count = caller
            .data_mut()
            .handle(handle)?
            .file
            .read_at(offset, &mut buffer)
            .map_err(encode_error)?;
        memory
            .write(&mut caller, ptr, &buffer[..count])
            .map_err(|_| FAILED)?;
        Ok(count as i32)
    })())
}

fn write<F: FileSystem>(
    mut caller: Caller<'_, Host<'_, F>>,
    handle: i32,
    offset: i32,
    ptr: i32,
    size: i32,
) -> Result<i32, wasmi::Error> {
    let status = code((|| {
        let (offset, ptr, size) = transfer(offset, ptr, size)?;
        let end = offset.checked_add(size).ok_or(FAILED)?;
        if end > MAX_FILE_SIZE {
            if cfg!(feature = "speedtest") {
                ostd::early_println!(
                    "LibOS SQLite write end {} exceeds port limit {}",
                    end,
                    MAX_FILE_SIZE
                );
            }
            return Err(FAILED);
        }
        let mut buffer = vec![0; size];
        memory(&caller)?
            .read(&caller, ptr, &mut buffer)
            .map_err(|_| FAILED)?;
        let host = caller.data_mut();
        let file = host.handle(handle)?;
        if let Err(error) = file.file.write_at(offset, &buffer) {
            if cfg!(feature = "speedtest") {
                ostd::early_println!("LibOS SQLite file write end {}: {:?}", end, error);
            }
            return Err(encode_error(error));
        }
        let path = file.path;
        if path == JOURNAL_ID
            && host
                .files
                .iter()
                .flatten()
                .any(|handle| handle.path == DATABASE_ID)
        {
            host.journal_written_with_database_open = true;
        }
        if path == DATABASE_ID && size != 0 {
            host.database_written = true;
        }
        // Wait for a data page so the disk contains the uncommitted row,
        // even if SQLite writes the page-one change counter first.
        if path == DATABASE_ID
            && offset != 0
            && size != 0
            && host.interrupt_database_write
            && host.journal_synced
        {
            host.handle(handle)?.file.sync().map_err(encode_error)?;
            host.interrupted = true;
        }
        Ok(0)
    })());
    if caller.data().interrupted() {
        return Err(wasmi::Error::new(
            "interrupted after durable database write",
        ));
    }
    Ok(status)
}
