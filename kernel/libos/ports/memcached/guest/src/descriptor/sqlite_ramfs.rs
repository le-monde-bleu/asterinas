// SPDX-License-Identifier: MPL-2.0

use alloc::{collections::BTreeMap, string::String, sync::Arc};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use aster_libos::files::ramfs::{self, Error, SharedRamFs};

use super::{Metadata, Stat};

static RAMFS: SharedRamFs = SharedRamFs::new();
const MAX_FILES: usize = 32;

struct Attributes {
    inode: u64,
    mode: AtomicU32,
    linked: AtomicBool,
}

pub(crate) struct Volume {
    files: BTreeMap<String, Arc<Attributes>>,
    next_inode: u64,
}

impl Volume {
    pub(crate) fn new() -> Self {
        Self {
            files: BTreeMap::new(),
            next_inode: 3,
        }
    }

    pub(super) fn lookup(&self, name: &str) -> Result<Option<File>, isize> {
        let Some(attrs) = self.files.get(name) else {
            return Ok(None);
        };
        Ok(Some(File {
            data: RAMFS.open(name).map_err(errno)?,
            attrs: attrs.clone(),
        }))
    }

    pub(super) fn create_file(&mut self, name: &str, mode: u32) -> Result<File, isize> {
        if self.files.len() >= MAX_FILES {
            return Err(-28);
        }
        let next_inode = self.next_inode.checked_add(1).ok_or(-28isize)?;
        let data = RAMFS.create(name).map_err(errno)?;
        let attrs = Arc::new(Attributes {
            inode: self.next_inode,
            mode: AtomicU32::new(0o100000 | (mode & 0o7777)),
            linked: AtomicBool::new(true),
        });
        self.files.insert(String::from(name), attrs.clone());
        self.next_inode = next_inode;
        Ok(File { data, attrs })
    }

    pub(super) fn remove(&mut self, name: &str) -> Result<(), isize> {
        RAMFS.unlink_file(name).map_err(errno)?;
        if let Some(attrs) = self.files.remove(name) {
            attrs.linked.store(false, Ordering::Relaxed);
        }
        Ok(())
    }

    pub(super) fn sync(&self) -> Result<(), isize> {
        Ok(())
    }
}

// No dirty batch, device or durable directory on the memory backend.
pub(super) const FILE_SYNC: aster_linux_ops::writeback::Capability =
    aster_linux_ops::writeback::Capability::Volatile;
pub(super) const DIRECTORY_SYNC: aster_linux_ops::writeback::Capability = FILE_SYNC;

pub(crate) struct File {
    data: ramfs::File<'static>,
    attrs: Arc<Attributes>,
}

impl File {
    pub(super) fn stat(&self) -> Result<Stat, isize> {
        Ok(Stat {
            metadata: Metadata {
                inode: self.attrs.inode,
                mode: self.attrs.mode.load(Ordering::Relaxed),
            },
            size: self.data.size(),
            links: u64::from(self.attrs.linked.load(Ordering::Relaxed)),
        })
    }

    pub(super) fn set_len(&mut self, size: usize) -> Result<(), isize> {
        self.data.set_len(size).map_err(errno)
    }

    pub(super) fn sync(&self, _mode: aster_linux_ops::writeback::SyncMode) -> Result<(), isize> {
        // Volatile requests complete in the shared dispatcher.
        Err(-95)
    }

    pub(super) fn chmod(&self, mode: u32) -> Result<(), isize> {
        self.attrs
            .mode
            .store(0o100000 | (mode & 0o7777), Ordering::Relaxed);
        Ok(())
    }

    pub(super) fn read_at(&self, offset: usize, buf: &mut [u8]) -> Result<usize, isize> {
        Ok(self.data.read_at(offset, buf))
    }

    pub(super) fn write_at(&mut self, offset: usize, buf: &[u8]) -> Result<(), isize> {
        self.data.write_at(offset, buf).map_err(errno)
    }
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
    }
}
