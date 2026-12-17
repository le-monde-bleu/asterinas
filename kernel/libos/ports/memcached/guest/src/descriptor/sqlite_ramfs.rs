// SPDX-License-Identifier: MPL-2.0

use alloc::{collections::BTreeMap, string::String, sync::Arc};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use aster_libos::files::ramfs::{self, Error, SharedRamFs};

use super::{Metadata, Stat};

static RAMFS: SharedRamFs = SharedRamFs::new();
const MAX_FILES: usize = 32;

use ostd::{mm::{FrameAllocOptions, UFrame, VmIo}, sync::Mutex};
use super::super::super::PAGE;

struct Cached {
    frame: UFrame,
    users: usize,
}

struct Attributes {
    pages: Mutex<BTreeMap<usize, Cached>>,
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

    #[cfg(feature = "nginx")]
    pub(crate) fn prepare_nginx(&mut self) -> Result<(), isize> {
        let config = include_bytes!("../../nginx.conf");
        self.create_file("/nginx.conf", 0o644)?
            .write_at(0, config)?;
        static BODY: [u8; 32768] = [b'N'; 32768];
        self.create_file("/index.html", 0o644)?.write_at(0, &BODY)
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
            pages: Mutex::new(BTreeMap::new()),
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
        let pages = self.attrs.pages.lock();
        // A shrink through a shared page would require reverse mapping and
        // synchronous revocation. Reject it before changing any bytes.
        if pages.keys().next_back().is_some_and(|at| *at + PAGE > size) {
            return Err(-16);
        }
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
        let pages = self.attrs.pages.lock();
        let n = self.data.read_at(offset, buf);
        for (&at, cached) in pages.range(offset / PAGE * PAGE..offset.saturating_add(n)) {
            let start = offset.max(at);
            let end = (offset + n).min(at + PAGE);
            cached.frame.read_bytes(start - at, &mut buf[start - offset..end - offset])
                .map_err(|_| -5isize)?;
        }
        Ok(n)
    }

    pub(super) fn write_at(&mut self, offset: usize, buf: &[u8]) -> Result<(), isize> {
        let pages = self.attrs.pages.lock();
        self.data.write_at(offset, buf).map_err(errno)?;
        for (&at, cached) in pages.range(offset / PAGE * PAGE..offset.saturating_add(buf.len())) {
            let start = offset.max(at);
            let end = (offset + buf.len()).min(at + PAGE);
            cached.frame.write_bytes(start - at, &buf[start - offset..end - offset])
                .map_err(|_| -5isize)?;
        }
        Ok(())
    }

    pub(super) fn acquire_page(&self, at: usize) -> Result<UFrame, isize> {
        let mut pages = self.attrs.pages.lock();
        if at + PAGE > self.data.size() { return Err(-22); }
        if let Some(page) = pages.get_mut(&at) {
            page.users += 1;
            return Ok(page.frame.clone());
        }
        let frame: UFrame = FrameAllocOptions::new().alloc_frame().map_err(|_| -12isize)?.into();
        let mut bytes = [0; PAGE];
        if self.data.read_at(at, &mut bytes) != PAGE { return Err(-5); }
        frame.write_bytes(0, &bytes).map_err(|_| -5isize)?;
        pages.insert(at, Cached { frame: frame.clone(), users: 1 });
        Ok(frame)
    }

    pub(super) fn flush_page(&mut self, at: usize, release: bool) -> Result<(), isize> {
        let mut pages = self.attrs.pages.lock();
        let page = pages.get_mut(&at).ok_or(-5isize)?;
        if release {
            page.users -= 1;
            if page.users != 0 { return Ok(()); }
        }
        let mut bytes = [0; PAGE];
        page.frame.read_bytes(0, &mut bytes).map_err(|_| -5isize)?;
        #[cfg(feature = "rollback-check")]
        if super::super::super::fault_check::reject_writeback() {
            return Err(-5);
        }
        self.data.write_at(at, &bytes).map_err(errno)?;
        if release { pages.remove(&at); }
        Ok(())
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
