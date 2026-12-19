// SPDX-License-Identifier: MPL-2.0

use alloc::{collections::BTreeMap, string::String, sync::Arc};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use aster_libos::files::ramfs::{self, Error};

use super::{Metadata, Stat};

const MAX_FILES: usize = 32;

use ostd::sync::Mutex;
#[cfg(feature = "shared-page-cache")]
use ostd::mm::{FrameAllocOptions, UFrame, VmIo};
#[cfg(feature = "shared-page-cache")]
use super::super::super::PAGE;

// Diagnostic counts include unlinked objects retained by a mapping.
#[cfg(feature = "rollback-check")]
mod audit {
    use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    pub(super) static NODES: AtomicUsize = AtomicUsize::new(0);
    pub(super) static PAGES: AtomicUsize = AtomicUsize::new(0);
    pub(super) static LEASES: AtomicUsize = AtomicUsize::new(0);
    impl Drop for super::Attributes {
        fn drop(&mut self) { NODES.fetch_sub(1, Relaxed); }
    }
    impl Drop for super::Cached {
        fn drop(&mut self) { PAGES.fetch_sub(1, Relaxed); }
    }
}

#[cfg(feature = "rollback-check")]
pub(super) fn gauge(which: usize) -> usize {
    match which {
        6 => audit::NODES.load(Ordering::Relaxed),
        7 => audit::PAGES.load(Ordering::Relaxed),
        8 => audit::LEASES.load(Ordering::Relaxed),
        _ => unreachable!(),
    }
}

#[cfg(feature = "shared-page-cache")]
struct Cached {
    frame: UFrame,
    users: usize,
}

struct Attributes {
    #[cfg(feature = "shared-page-cache")]
    pages: Mutex<BTreeMap<usize, Cached>>,
    // Preserve the inode critical section even without a cache or frame map.
    #[cfg(not(feature = "shared-page-cache"))]
    io: Mutex<()>,
    inode: u64,
    mode: AtomicU32,
    linked: AtomicBool,
}

pub(crate) struct Volume {
    files: BTreeMap<String, File>,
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
        Ok(self.files.get(name).cloned())
    }

    pub(super) fn create_file(&mut self, name: &str, mode: u32) -> Result<File, isize> {
        let inode = self.next_inode;
        let full = self.files.len() >= MAX_FILES;
        let file = aster_vfs::open::insert(
            &mut self.files,
            |files| files.contains_key(name),
            || -17isize,
            || {
                if full || inode == u64::MAX { return Err(-28); }
                #[cfg(feature = "rollback-check")]
                audit::NODES.fetch_add(1, Ordering::Relaxed);
                Ok(File {
                    data: ramfs::File::anonymous(),
                    attrs: Arc::new(Attributes {
                        #[cfg(feature = "shared-page-cache")]
                        pages: Mutex::new(BTreeMap::new()),
                        #[cfg(not(feature = "shared-page-cache"))]
                        io: Mutex::new(()),
                        inode,
                        mode: AtomicU32::new(0o100000 | (mode & 0o7777)),
                        linked: AtomicBool::new(true),
                    }),
                })
            },
            |files, file| { files.insert(String::from(name), file.clone()); },
        )?;
        self.next_inode += 1;
        Ok(file)
    }

    pub(super) fn remove(&mut self, name: &str) -> Result<(), isize> {
        let file = self.files.remove(name).ok_or(-2isize)?;
        file.attrs.linked.store(false, Ordering::Relaxed);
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

#[derive(Clone)]
pub(crate) struct File {
    data: ramfs::File<'static>,
    attrs: Arc<Attributes>,
}

impl File {
    #[cfg(feature = "record-lock")]
    pub(super) fn identity(&self) -> u64 { self.attrs.inode }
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
        #[cfg(not(feature = "shared-page-cache"))]
        let _io = self.attrs.io.lock();
        #[cfg(feature = "shared-page-cache")]
        let pages = self.attrs.pages.lock();
        // A shrink through a shared page would require reverse mapping and
        // synchronous revocation. Reject it before changing any bytes.
        #[cfg(feature = "shared-page-cache")]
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
        #[cfg(not(feature = "shared-page-cache"))]
        let _io = self.attrs.io.lock();
        #[cfg(feature = "shared-page-cache")]
        let pages = self.attrs.pages.lock();
        let (_, count) = aster_vfs::read_window(self.data.size(), offset, buf.len());
        let n = self.data.read_at(offset, &mut buf[..count]);
        #[cfg(feature = "shared-page-cache")]
        for (&at, cached) in pages.range(offset / PAGE * PAGE..offset.saturating_add(n)) {
            let start = offset.max(at);
            let end = (offset + n).min(at + PAGE);
            cached.frame.read_bytes(start - at, &mut buf[start - offset..end - offset])
                .map_err(|_| -5isize)?;
        }
        Ok(n)
    }

    pub(super) fn write_at(&mut self, offset: usize, buf: &[u8]) -> Result<(), isize> {
        #[cfg(not(feature = "shared-page-cache"))]
        let _io = self.attrs.io.lock();
        #[cfg(feature = "shared-page-cache")]
        let pages = self.attrs.pages.lock();
        self.data.write_at(offset, buf).map_err(errno)?;
        #[cfg(feature = "shared-page-cache")]
        for (&at, cached) in pages.range(offset / PAGE * PAGE..offset.saturating_add(buf.len())) {
            let start = offset.max(at);
            let end = (offset + buf.len()).min(at + PAGE);
            cached.frame.write_bytes(start - at, &buf[start - offset..end - offset])
                .map_err(|_| -5isize)?;
        }
        Ok(())
    }

    #[cfg(feature = "shared-page-cache")]
    pub(super) fn acquire_page(&self, at: usize) -> Result<UFrame, isize> {
        aster_vfs::cache::acquire(
            || self.attrs.pages.lock(),
            |pages| {
                let page = pages.get_mut(&at)?;
                page.users += 1;
                #[cfg(feature = "rollback-check")]
                audit::LEASES.fetch_add(1, Ordering::Relaxed);
                Some(page.frame.clone())
            },
            |mut pages| {
                if at.checked_add(PAGE).is_none_or(|end| end > self.data.size()) { return Err(-22); }
                let frame: UFrame = FrameAllocOptions::new().alloc_frame().map_err(|_| -12isize)?.into();
                let mut bytes = [0; PAGE];
                if self.data.read_at(at, &mut bytes) != PAGE { return Err(-5); }
                frame.write_bytes(0, &bytes).map_err(|_| -5isize)?;
                #[cfg(feature = "rollback-check")]
                {
                    audit::PAGES.fetch_add(1, Ordering::Relaxed);
                    audit::LEASES.fetch_add(1, Ordering::Relaxed);
                }
                pages.insert(at, Cached { frame: frame.clone(), users: 1 });
                Ok(frame)
            },
        )
    }

    #[cfg(feature = "shared-page-cache")]
    pub(super) fn flush_page(&mut self, at: usize, release: bool) -> Result<(), isize> {
        let mut pages = self.attrs.pages.lock();
        let page = pages.get_mut(&at).ok_or(-5isize)?;
        if release {
            page.users = page.users.checked_sub(1).ok_or(-5isize)?;
            #[cfg(feature = "rollback-check")]
            audit::LEASES.fetch_sub(1, Ordering::Relaxed);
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
