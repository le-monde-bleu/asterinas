// SPDX-License-Identifier: MPL-2.0

use alloc::{vec, vec::Vec};

use aster_libos::files::writable::{Error, File, FileSystem};
use wasmi::{Caller, Extern, Linker, Memory};

const FAILED: i32 = -1;
const NOT_FOUND: i32 = -2;
const MAX_HANDLES: usize = 8;
const MAX_TRANSFER: usize = 64 * 1024;
const DATABASE_ID: i32 = 1;
const JOURNAL_ID: i32 = 2;
const MAX_JOURNAL_BATCH: usize = 64 * 1024;

pub(super) struct Host<'a, F: FileSystem + 'a> {
    filesystem: &'a F,
    file_limit: usize,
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
    journal: Option<JournalBatch>,
}

#[derive(Default)]
struct JournalBatch {
    offset: usize,
    bytes: Vec<u8>,
}

impl JournalBatch {
    // The import bounds and checks the end offset before accepting a write.
    fn stage(&mut self, offset: usize, data: &[u8]) -> Result<bool, Error> {
        let end = offset + data.len();
        let old_end = self.offset + self.bytes.len();
        let (start, stop) = if self.bytes.is_empty() {
            (offset, end)
        } else {
            if end < self.offset || offset > old_end {
                return Ok(false);
            }
            (offset.min(self.offset), end.max(old_end))
        };
        let len = stop - start;
        if len > MAX_JOURNAL_BATCH {
            return Ok(false);
        }
        let old_len = self.bytes.len();
        self.bytes
            .try_reserve_exact(len - old_len)
            .map_err(|_| Error::Io)?;
        self.bytes.resize(len, 0);
        if old_len != 0 && start < self.offset {
            self.bytes.copy_within(..old_len, self.offset - start);
        }
        self.bytes[offset - start..end - start].copy_from_slice(data);
        self.offset = start;
        Ok(true)
    }

    fn end(&self) -> usize {
        if self.bytes.is_empty() {
            0
        } else {
            self.offset + self.bytes.len()
        }
    }
}

impl<F: File> Handle<F> {
    fn flush_journal(&mut self) -> Result<(), Error> {
        if let Some(batch) = &mut self.journal
            && !batch.bytes.is_empty()
        {
            self.file.write_at(batch.offset, &batch.bytes)?;
            batch.bytes.clear();
        }
        Ok(())
    }

    fn size(&mut self) -> Result<usize, Error> {
        let size = self.file.size()?;
        Ok(size.max(self.journal.as_ref().map_or(0, JournalBatch::end)))
    }

    fn read_at(&mut self, offset: usize, buffer: &mut [u8]) -> Result<usize, Error> {
        let count = self.file.read_at(offset, buffer)?;
        let Some(batch) = &self.journal else {
            return Ok(count);
        };
        let end = batch.end();
        let visible = count.max(end.saturating_sub(offset).min(buffer.len()));
        buffer[count..visible].fill(0);
        let start = offset.max(batch.offset);
        let stop = (offset + visible).min(end);
        if start < stop {
            buffer[start - offset..stop - offset]
                .copy_from_slice(&batch.bytes[start - batch.offset..stop - batch.offset]);
        }
        Ok(visible)
    }

    fn write_at(&mut self, offset: usize, data: &[u8]) -> Result<(), Error> {
        if data.is_empty() {
            return Ok(());
        }
        if let Some(batch) = &mut self.journal {
            if batch.stage(offset, data)? {
                return Ok(());
            }
            self.flush_journal()?;
            if let Some(batch) = &mut self.journal
                && batch.stage(offset, data)?
            {
                return Ok(());
            }
        }
        self.file.write_at(offset, data)
    }
}

impl<'a, F: FileSystem> Host<'a, F> {
    pub(super) fn new(filesystem: &'a F, file_limit: usize) -> Self {
        Self {
            filesystem,
            file_limit,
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
        let mut batch_journal = cfg!(feature = "ext2") && id == JOURNAL_ID;
        if batch_journal {
            // With multiple journal handles, use the backing file for visibility.
            for handle in self.files.iter_mut().flatten().filter(|h| h.path == id) {
                handle.flush_journal().map_err(encode_error)?;
                handle.journal = None;
                batch_journal = false;
            }
        }
        let handle = Some(Handle {
            path: id,
            file,
            journal: batch_journal.then(JournalBatch::default),
        });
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
        let mut handle = slot.take().ok_or(FAILED)?;
        handle.flush_journal().map_err(encode_error)?;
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
                let size = caller.data_mut().handle(id)?.size().map_err(encode_error)?;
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
                handle.flush_journal().map_err(encode_error)?;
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
                    .filter(|&size| size <= caller.data().file_limit)
                    .ok_or(FAILED)?;
                let handle = caller.data_mut().handle(id)?;
                handle.flush_journal().map_err(encode_error)?;
                handle.file.set_len(size).map_err(encode_error)?;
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
        if end > caller.data().file_limit {
            if cfg!(feature = "speedtest") {
                ostd::early_println!(
                    "LibOS SQLite write end {} exceeds port limit {}",
                    end,
                    caller.data().file_limit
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
        if let Err(error) = file.write_at(offset, &buffer) {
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
