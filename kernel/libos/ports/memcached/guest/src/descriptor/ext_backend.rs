// SPDX-License-Identifier: MPL-2.0

use alloc::{
    collections::BTreeMap,
    sync::{Arc, Weak},
    vec::Vec,
};
use core::cell::RefCell;

use aster_libos::{
    block,
    ext2::{Access, CleanPolicy, Error, Ext2, SharedExt2, SharedFile},
};
use aster_linux_ops::writeback::{Capability, SyncMode};
use ostd::sync::Mutex;
use spin::Once;

use super::{Metadata, Stat};

// The ELF fixture supplies its own time, as does the SQLite Wasm probe.
const TIME: u32 = 1_700_000_000;
// Buffered and journal modes share a per-inode batch. Both sync intents
// require a complete commit. Directories additionally drain the volume.
pub(super) const FILE_SYNC: Capability = Capability::FullOnly;
pub(super) const DIRECTORY_SYNC: Capability = Capability::Volume;
const MAX_BATCH: usize = 64 * 1024;
const FILE_BLOCK: usize = 4096;
static MOUNT: Once<Result<SharedExt2, Error>> = Once::new();

#[derive(Clone, Copy, Default)]
enum WriteMode {
    #[default]
    Synchronous,
    Journal,
    Buffered,
}

fn options() -> Result<(CleanPolicy, WriteMode, bool, usize), Error> {
    let mut limit = MAX_BATCH;
    let mut clean = CleanPolicy::PerCommit;
    let mut mode = WriteMode::Synchronous;
    let mut defer_journal_create = false;
    for arg in ostd::boot::boot_info()
        .kernel_cmdline
        .split_ascii_whitespace()
    {
        if let Some(value) = arg.strip_prefix("libos.ext2_batch_bytes=") {
            limit = match value {
                "16384" => 16384,
                "65536" => MAX_BATCH,
                _ => return Err(Error::InvalidPath),
            };
        } else if let Some(value) = arg.strip_prefix("libos.ext2_clean_policy=") {
            clean = match value {
                "per-commit" => CleanPolicy::PerCommit,
                // Requires offline repair after interrupted mounts. Never enable
                // this policy on a production SQLite image via boot arguments.
                #[cfg(feature = "ext2-recovery-check")]
                "until-unmount" => CleanPolicy::UntilUnmount,
                _ => return Err(Error::InvalidPath),
            };
        } else if let Some(value) = arg.strip_prefix("libos.sqlite_ext2_writes=") {
            mode = match value {
                "synchronous" => WriteMode::Synchronous,
                "journal" => WriteMode::Journal,
                "buffered" => WriteMode::Buffered,
                _ => return Err(Error::InvalidPath),
            };
        } else if let Some(value) = arg.strip_prefix("libos.sqlite_ext2_journal_create=") {
            defer_journal_create = match value {
                "synchronous" => false,
                "deferred" => true,
                _ => return Err(Error::InvalidPath),
            };
        }
    }
    if defer_journal_create && matches!(mode, WriteMode::Synchronous) {
        return Err(Error::InvalidPath);
    }
    Ok((clean, mode, defer_journal_create, limit))
}

pub(super) fn check_storage() -> Result<(), isize> {
    filesystem().map(|_| ())
}

fn filesystem() -> Result<&'static SharedExt2, isize> {
    MOUNT
        .call_once(|| {
            let (policy, _, _, _) = options()?;
            let disk = block::lookup_by_name("vda").ok_or(Error::NotFound)?;
            Ext2::mount_with_policy(disk, Access::ReadWrite, policy).map(SharedExt2::new)
        })
        .as_ref()
        .map_err(|&error| errno(error))
}

pub(crate) struct Volume {
    batches: RefCell<BTreeMap<usize, Weak<Mutex<WriteBatch>>>>,
}

impl Volume {
    pub(super) fn rename(&mut self, from: &str, to: &str) -> Result<usize, isize> {
        require_direct()?;
        filesystem()?.rename_file(from, to, TIME).map_err(errno)?;
        Ok(0)
    }

    pub(crate) fn new() -> Self {
        Self {
            batches: RefCell::new(BTreeMap::new()),
        }
    }

    pub(super) fn lookup(&self, name: &str) -> Result<Option<File>, isize> {
        match filesystem()?.open(name) {
            Ok(file) => self.file(file, name).map(Some),
            Err(Error::NotFound) => Ok(None),
            Err(error) => Err(errno(error)),
        }
    }

    pub(super) fn create_file(&mut self, name: &str, mode: u32) -> Result<File, isize> {
        let (_, _, defer_journal_create, _) = options().map_err(errno)?;
        let fs = filesystem()?;
        let file = if defer_journal_create && name.ends_with("-journal") {
            fs.create_deferred(name, mode as u16, TIME)
        } else {
            fs.create_with_permissions(name, mode as u16, TIME)
        };
        self.file(file.map_err(errno)?, name)
    }

    pub(super) fn remove(&mut self, name: &str) -> Result<(), isize> {
        filesystem()?.remove_file(name, TIME).map_err(errno)
    }

    pub(super) fn sync(&self) -> Result<(), isize> {
        filesystem()?.sync().map_err(errno)
    }

    pub(super) fn finish(&self) -> Result<(), isize> {
        match MOUNT.get() {
            Some(Ok(mount)) => mount.finish().map_err(errno),
            _ => Ok(()),
        }
    }

    fn file(&self, file: SharedFile<'static>, name: &str) -> Result<File, isize> {
        let (_, mode, _, limit) = options().map_err(errno)?;
        let batch = if matches!(mode, WriteMode::Synchronous) {
            None
        } else {
            let ino = file.inode();
            let mut batches = self.batches.borrow_mut();
            batches.retain(|_, batch| batch.strong_count() != 0);
            let batch = match batches.get(&ino).and_then(Weak::upgrade) {
                Some(batch) => batch,
                None => {
                    let batch = Arc::new(Mutex::new(WriteBatch { limit, ..WriteBatch::default() }));
                    batches.insert(ino, Arc::downgrade(&batch));
                    batch
                }
            };
            let journal = name.ends_with("-journal");
            if matches!(mode, WriteMode::Buffered) || journal {
                let mut state = batch.lock();
                state.enabled = true;
                state.cache_header |= journal;
                state.cache_reads |= !journal;
            }
            Some(batch)
        };
        Ok(File { file, batch })
    }
}

pub(crate) struct File {
    file: SharedFile<'static>,
    batch: Option<Arc<Mutex<WriteBatch>>>,
}

pub(super) fn require_direct() -> Result<(), isize> {
    match options().map_err(errno)? {
        (_, WriteMode::Synchronous, false, _) => Ok(()),
        _ => Err(-95),
    }
}

impl File {
    pub(super) fn append(&mut self, bytes: &[u8]) -> Result<usize, isize> {
        self.file.append(bytes, super::MAX_FILE_SIZE, TIME).map_err(errno)
    }

    #[cfg(feature = "record-lock")]
    pub(super) fn identity(&self) -> u64 { self.file.inode() as u64 }
    pub(super) fn stat(&self) -> Result<Stat, isize> {
        let batch = self.batch.as_ref().map(|batch| batch.lock());
        let inode = self.file.metadata().map_err(errno)?;
        Ok(Stat {
            metadata: Metadata {
                inode: inode.inode as u64,
                mode: u32::from(inode.mode),
            },
            size: inode
                .size
                .max(batch.as_ref().map_or(0, |batch| batch.end())),
            links: u64::from(inode.links),
        })
    }

    pub(super) fn set_len(&mut self, size: usize) -> Result<(), isize> {
        // A second open can stage writes outside the descriptor table lock.
        // Keep the inode batch locked through the actual size change.
        let mut batch = self.batch.as_ref().map(|shared| shared.lock());
        if let Some(batch) = batch.as_mut() {
            // Writing the entire batch can itself fail with ENOSPC when
            // shrinking a full filesystem. Persist only the surviving prefix.
            // Keep the overlay until set_len succeeds, including on retry.
            if size < batch.end() {
                let keep = size.saturating_sub(batch.offset);
                if keep != 0 {
                    self.file
                        .write_at(batch.offset, &batch.bytes[..keep], TIME)
                        .map_err(errno)?;
                }
            } else {
                batch.flush(&mut self.file)?;
            }
        }
        self.file.flush_creation().map_err(errno)?;
        self.file.set_len(size, TIME).map_err(errno)?;
        if let Some(mut batch) = batch {
            batch.bytes.clear();
            batch.header.clear();
            batch.clean_first_block = None;
        }
        Ok(())
    }

    pub(super) fn sync(&mut self, mode: SyncMode) -> Result<(), isize> {
        debug_assert_eq!(mode, SyncMode::Full);
        if let Some(batch) = &self.batch
            && batch.lock().flush(&mut self.file)?
        {
            // The ext2 write commits its data and any prerequisite creation
            // before returning. No descriptor table lock spans the device wait.
            return Ok(());
        }
        self.file.sync().map_err(errno)
    }

    pub(super) fn chmod(&self, mode: u32) -> Result<(), isize> {
        self.file.set_permissions(mode as u16, TIME).map_err(errno)
    }

    pub(super) fn read_at(&mut self, offset: usize, buf: &mut [u8]) -> Result<usize, isize> {
        let Some(batch) = &self.batch else {
            return self.file.read_at(offset, buf).map_err(errno);
        };
        let mut batch = batch.lock();
        let count = batch.read_disk(&mut self.file, offset, buf)?;
        let visible = count.max(batch.end().saturating_sub(offset).min(buf.len()));
        buf[count..visible].fill(0);
        let start = offset.max(batch.offset);
        let end = (offset + visible).min(batch.end());
        if start < end {
            buf[start - offset..end - offset]
                .copy_from_slice(&batch.bytes[start - batch.offset..end - batch.offset]);
        }
        Ok(visible)
    }

    pub(super) fn write_at(&mut self, offset: usize, buf: &[u8]) -> Result<(), isize> {
        if let Some(batch) = &self.batch {
            let mut batch = batch.lock();
            if !batch.enabled {
                return self.file.write_at(offset, buf, TIME).map_err(errno);
            }
            if batch.stage(offset, buf)? {
                return Ok(());
            }
            batch.flush(&mut self.file)?;
            if batch.stage(offset, buf)? {
                return Ok(());
            }
            if offset < FILE_BLOCK {
                batch.header.clear();
            }
            batch.clean_first_block = None;
            // Keep the inode batch serialized with truncate through direct I/O.
            return self.file.write_at(offset, buf, TIME).map_err(errno);
        }
        self.file.write_at(offset, buf, TIME).map_err(errno)
    }

    pub(super) fn flush_pending(&mut self) -> Result<(), isize> {
        if let Some(batch) = &self.batch {
            batch.lock().flush(&mut self.file)?;
        }
        self.file.flush_creation().map_err(errno)
    }
}

#[derive(Default)]
struct WriteBatch {
    limit: usize,
    enabled: bool,
    cache_header: bool,
    cache_reads: bool,
    // A full first block from a successful write, shared by all handles.
    header: Vec<u8>,
    clean_first_block: Option<Vec<u8>>,
    offset: usize,
    bytes: Vec<u8>,
}

impl WriteBatch {
    fn read_disk(
        &mut self,
        file: &mut SharedFile<'_>,
        offset: usize,
        buf: &mut [u8],
    ) -> Result<usize, isize> {
        if !self.cache_reads || offset >= FILE_BLOCK || buf.len() > FILE_BLOCK - offset {
            return file.read_at(offset, buf).map_err(errno);
        }
        if self.clean_first_block.is_none() {
            let mut block = Vec::new();
            if block.try_reserve_exact(FILE_BLOCK).is_err() {
                return file.read_at(offset, buf).map_err(errno);
            }
            block.resize(FILE_BLOCK, 0);
            let size = file.read_at(0, &mut block).map_err(errno)?;
            block.truncate(size);
            self.clean_first_block = Some(block);
        } else {
            file.check_readable().map_err(errno)?;
        }
        let bytes = self.clean_first_block.as_deref().unwrap_or_default();
        let count = bytes.len().saturating_sub(offset).min(buf.len());
        if count != 0 {
            buf[..count].copy_from_slice(&bytes[offset..offset + count]);
        }
        Ok(count)
    }

    fn end(&self) -> usize {
        if self.bytes.is_empty() {
            0
        } else {
            self.offset + self.bytes.len()
        }
    }

    fn stage(&mut self, offset: usize, input: &[u8]) -> Result<bool, isize> {
        let end = offset.checked_add(input.len()).ok_or(-27isize)?;
        let (start, stop) = if self.bytes.is_empty() {
            (offset, end)
        } else {
            let old_end = self.end();
            if end < self.offset || offset > old_end {
                return Ok(false);
            }
            (offset.min(self.offset), end.max(old_end))
        };
        let len = stop - start;
        if len > self.limit {
            return Ok(false);
        }
        let old_len = self.bytes.len();
        self.bytes
            .try_reserve_exact(len - old_len)
            .map_err(|_| -12isize)?;
        self.bytes.resize(len, 0);
        if old_len != 0 && start < self.offset {
            self.bytes.copy_within(..old_len, self.offset - start);
        }
        self.bytes[offset - start..end - start].copy_from_slice(input);
        self.offset = start;
        Ok(true)
    }

    fn flush(&mut self, file: &mut SharedFile<'_>) -> Result<bool, isize> {
        if self.bytes.is_empty() {
            return Ok(false);
        }
        self.clean_first_block = None;
        let end = self.end();
        if end <= FILE_BLOCK && !self.header.is_empty() {
            self.header[self.offset..end].copy_from_slice(&self.bytes);
            if let Err(err) = file.write_at(0, &self.header, TIME) {
                self.header.clear();
                return Err(errno(err));
            }
        } else {
            if self.offset < FILE_BLOCK {
                self.header.clear();
            }
            file.write_at(self.offset, &self.bytes, TIME)
                .map_err(errno)?;
            if self.cache_header
                && self.offset == 0
                && end >= FILE_BLOCK
                && self.header.try_reserve_exact(FILE_BLOCK).is_ok()
            {
                self.header.extend_from_slice(&self.bytes[..FILE_BLOCK]);
            }
        }
        self.bytes.clear();
        Ok(true)
    }
}

#[cfg(feature = "redis-aof-default")]
pub(super) fn child(name: &str) -> Result<super::Metadata, isize> {
    let (ino, mode) = filesystem()?.child_directory(name).map_err(errno)?;
    Ok(super::Metadata { inode: ino as u64, mode: 0o40000 | u32::from(mode & 0o777) })
}

#[cfg(feature = "redis-aof-default")]
pub(super) fn mkdir(name: &str, mode: u16) -> Result<usize, isize> {
    filesystem()?.mkdir_root(name, mode, TIME).map_err(errno)?;
    Ok(0)
}

fn errno(error: Error) -> isize {
    match error {
        Error::InvalidPath => -22,
        Error::NotFound => -2,
        Error::NotDirectory => -20,
        Error::NotFile => -21,
        Error::AlreadyExists => -17,
        Error::Busy => -16,
        Error::TooLarge => -27,
        Error::NoMemory => -12,
        Error::NoSpace => -28,
        Error::ReadOnly => -30,
        Error::Unsupported => -95,
        Error::InvalidVolume | Error::Io => -5,
    }
}
