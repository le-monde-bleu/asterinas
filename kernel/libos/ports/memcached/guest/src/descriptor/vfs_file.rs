// SPDX-License-Identifier: MPL-2.0

use alloc::sync::Arc;

use aster_linux_ops::{
    path_lock::{self, LockCommand, RangeError},
    writeback::{self, LengthError, Removal, SyncMode, Target},
};
use aster_open_file::{Access, OpenState, Position, copied};
use ostd::{
    mm::{FallibleVmRead, FallibleVmWrite, VmReader, VmSpace, VmWriter},
    sync::Mutex,
};

use super::{CLOEXEC, Files, Kind, NONBLOCK};

#[cfg_attr(feature = "disk-file", path = "ext_backend.rs")]
#[cfg_attr(not(feature = "disk-file"), path = "ram_backend.rs")]
mod storage;

use storage::File;
#[cfg(feature = "disk-file")]
pub(crate) fn check_storage() -> Result<(), isize> {
    storage::check_storage()
}
pub(super) use storage::Volume;

const CREATE: usize = 0o100;
const EXCLUSIVE: usize = 0o200;
const APPEND: usize = 0o2000;
const TRUNCATE: usize = 0o1000;
const LARGEFILE: usize = 0o100000;
const DIRECTORY: usize = 0o200000;
const NOFOLLOW: usize = 0o400000;

const OWNER: u32 = 1000;
const MAX_FILE_SIZE: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(super) struct Metadata {
    inode: u64,
    mode: u32,
}

pub(super) struct Stat {
    metadata: Metadata,
    size: usize,
    links: u64,
}

pub(super) enum Handle {
    Directory(Metadata),
    Regular {
        data: File,
        state: OpenState<usize>,
        position: Position,
    },
}

impl Volume {
    fn open(&mut self, path: &str, flags: usize, mode: u32) -> Result<Handle, isize> {
        #[cfg(not(feature = "file-write"))]
        if flags & (CREATE | TRUNCATE | 3) != 0 {
            return Err(-30);
        }
        if flags & APPEND != 0 {
            #[cfg(feature = "disk-file")]
            storage::require_direct()?;
            #[cfg(not(feature = "disk-file"))]
            return Err(-95);
        }
        let access = Access::from_flags(flags).ok_or(-22isize)?;
        if flags
            & !(3
                | CREATE
                | EXCLUSIVE
                | APPEND
                | TRUNCATE
                | LARGEFILE
                | DIRECTORY
                | NOFOLLOW
                | CLOEXEC
                | NONBLOCK)
            != 0
        {
            return Err(-22);
        }
        if !path_lock::valid_open(
            flags & CREATE != 0,
            flags & DIRECTORY != 0,
            false,
            false,
            access.writable(),
        ) {
            return Err(-22);
        }
        let validate = |is_dir| {
            use aster_vfs::open;
            open::existing(flags & CREATE != 0, flags & EXCLUSIVE != 0, flags & DIRECTORY != 0, is_dir)
                .map_err(|e| match e {
                    open::Error::Exists => -17isize,
                    open::Error::IsDirectory => -21,
                    open::Error::NotDirectory => -20,
                })
        };
        if let Some(metadata) = directory_at(path)? {
            validate(true)?;
            return if access.writable() || flags & (CREATE | TRUNCATE) != 0 {
                Err(-21)
            } else {
                Ok(Handle::Directory(metadata))
            };
        }
        let name = file_name(path)?;
        #[cfg(feature = "static-assets")]
        if name != "/nginx.pid" && (access.writable() || flags & (CREATE | TRUNCATE) != 0) {
            return Err(-30);
        }
        let existing = self.lookup(name)?;
        if existing.is_none() && flags & DIRECTORY != 0 {
            return Err(-2);
        }
        if flags & TRUNCATE != 0 && !access.writable() {
            return Err(-22);
        }
        let mut data = match existing {
            Some(file) => {
                validate(false)?;
                // All regular files belong to the guest's single unprivileged owner.
                // Check on reopen, before truncation. Existing descriptions retain access.
                let mode = file.stat()?.metadata.mode;
                if (access.readable() && mode & 0o400 == 0)
                    || (access.writable() && mode & 0o200 == 0)
                {
                    return Err(-13);
                }
                file
            }
            None if flags & CREATE != 0 => self.create_file(name, mode)?,
            None => return Err(-2),
        };
        if flags & TRUNCATE != 0 {
            data.set_len(0)?;
        }
        Ok(Handle::Regular {
            data,
            state: OpenState {
                access,
                flags: flags & (NONBLOCK | APPEND),
            },
            position: Position::default(),
        })
    }

    fn unlink(&mut self, path: &str) -> Result<usize, isize> {
        #[cfg(feature = "static-assets")]
        if path != "/volume/nginx.pid" { return Err(-30); }
        if let Some(base) = path.strip_suffix('/') {
            if directory(path).is_some() {
                return Err(-21);
            }
            self.lookup(file_name(base)?)?.ok_or(-2isize)?;
            return Err(writeback::trailing_slash(false, -21, -20));
        }
        self.remove(file_name(path)?)?;
        Ok(0)
    }

    fn stat(&self, path: &str) -> Result<Stat, isize> {
        if let Some(metadata) = directory_at(path)? {
            return Ok(Stat {
                metadata,
                size: 0,
                links: 2,
            });
        }
        self.lookup(file_name(path)?)?.ok_or(-2isize)?.stat()
    }
}

/// Pin the open file under the table lock. Neither the table nor the file
/// stays locked while copying the result to the current user address space.
pub(crate) fn positioned_vfs(
    write: bool,
    files: &Files,
    space: &VmSpace,
    fd: i32,
    address: usize,
    count: usize,
    offset: i64,
) -> Result<usize, isize> {
    aster_linux_ops::positioned_io(
        offset,
        count,
        || -22isize,
        || {
            let object = files.pin(fd).ok_or(-9isize)?;
            if let Some(handle) = &object.vfs {
                return Ok(handle.clone());
            }
            match &object.entry.lock().kind {
                Kind::PipeRead(_) | Kind::PipeWrite(_) => Err(-29),
                _ => Err(-22),
            }
        },
        |handle, start, length| {
            if write {
                let written = handle
                    .lock()
                    .transfer(true, space, address, length, Some(start))?;
                #[cfg(feature = "disk-file")]
                flush_if_detached(files, fd, handle, written)?;
                return Ok(written);
            }
            // Pin one description across bounded copies. An artificial 4 KiB
            // short read makes a static file server treat a larger file as truncated.
            let mut file = handle.lock();
            let mut done = 0;
            loop {
                let result = address.checked_add(done).zip(start.checked_add(done))
                    .ok_or(-14isize)
                    .and_then(|(addr, offset)| file.transfer(false, space, addr, length - done, Some(offset)));
                let n = match result {
                    Ok(n) => n,
                    Err(_) if done > 0 => break,
                    Err(e) => return Err(e),
                };
                done += n;
                if !cfg!(feature = "static-assets") || n < 4096 || done == length { break; }
            }
            Ok(done)
        },
        // This guest has no VFS access-event subscribers.
        |_| {},
    )
}

// An operation that was pinned before close may finish after its flush.
// Drop the handle guard before taking the table lock. Reuse cannot redirect I/O.
#[cfg(feature = "disk-file")]
fn flush_if_detached(
    files: &Files,
    fd: i32,
    handle: &Arc<Mutex<Handle>>,
    written: usize,
) -> Result<(), isize> {
    if written == 0 {
        return Ok(());
    }
    let attached = {
        let table = files.table.lock();
        table
            .entries
            .get(fd as usize)
            .filter(|s| s.closing.is_none())
            .and_then(|s| s.object.vfs.as_ref())
            .is_some_and(|current| Arc::ptr_eq(current, handle))
    };
    if !attached {
        handle.lock().flush_pending()?;
    }
    Ok(())
}

// Pin one description and serialize the entire vector. Copy at most one
// transaction on write so a competing append cannot split the prefix.
#[cfg(feature = "disk-file")]
pub(crate) fn vectors_vfs(
    files: &Files, fd: i32, object: &super::Object, space: &VmSpace,
    write: bool, vectors: &[(usize, usize)],
) -> Result<isize, isize> {
    let handle = object.vfs.as_ref().ok_or(-9isize)?;
    let mut file = handle.lock();
    if !write {
        return aster_io_abi::vectors(vectors.iter().copied(), |base, len, _| {
            file.transfer(false, space, base, len, None).map_or_else(|e| e, |n| n as isize)
        });
    }
    let Handle::Regular { data, state, position } = &mut *file else { return Err(-21); };
    if !state.access.writable() { return Err(-9); }
    let mut bytes = [0u8; 4096];
    let mut done = 0;
    let n = aster_io_abi::vectors(vectors.iter().copied(), |base, len, _| {
        let limit = len.min(bytes.len() - done);
        if limit == 0 { return 0; }
        let Ok(mut reader) = space.reader(base, limit) else { return -14; };
        let Ok(n) = copied(reader.read_fallible(&mut VmWriter::from(&mut bytes[done..done+limit]))) else {
            return -14;
        };
        done += n;
        n as isize
    })?;
    if n == 0 { return Ok(0); }
    if state.flags & APPEND != 0 {
        let end = data.append(&bytes[..done])?;
        position.set(end, || -75isize)?;
    } else {
        position.transfer(done, None, || -75isize, |offset| {
            check_size(offset.checked_add(done).ok_or(-27isize)?)?;
            data.write_at(offset, &bytes[..done])?;
            Ok(done)
        })?;
    }
    drop(file);
    flush_if_detached(files, fd, handle, done)?;
    Ok(n)
}

pub(crate) fn sequential_vfs(
    _files: &Files,
    _fd: i32,
    object: &super::Object,
    write: bool,
    space: &VmSpace,
    address: usize,
    count: usize,
) -> Option<Result<usize, isize>> {
    let handle = object.vfs.as_ref()?;
    Some((|| {
        let n = handle.lock().transfer(write, space, address, count, None)?;
        #[cfg(feature = "disk-file")]
        if write {
            flush_if_detached(_files, _fd, handle, n)?;
        }
        aster_linux_ops::complete_io(handle, count, n, || -22isize, |_| {})
    })())
}

pub(crate) fn handles_syscall(number: usize) -> bool {
    (cfg!(feature = "disk-file") && matches!(number, 76 | 82)) || (cfg!(any(feature = "static-assets", feature = "redis-aof")) && number == 83) || matches!(
        number,
        2 | 4..=6 | 8 | 72 | 74 | 75 | 77 | 87 | 91 | 93 | 257 | 262 | 263 | 306
    )
}

impl Files {
    #[cfg(feature = "rollback-check")]
    pub(crate) fn file_gauge(&self, which: usize) -> usize {
        if which == 9 {
            self.table.lock().entries.idxes_and_items().count()
        } else {
            storage::gauge(which)
        }
    }

    #[cfg(feature = "object-read")]
    pub(crate) fn prepare_fixture(&self) -> Result<(), isize> {
        self.vfs.lock().create_file("/fixture", 0o444)?;
        Ok(())
    }

    #[cfg(feature = "static-assets")]
    pub(crate) fn install_asset(&self, name: &str, bytes: &[u8]) -> Result<(), isize> {
        self.vfs.lock().create_file(file_name(name)?, 0o644)?.write_at(0, bytes)
    }

    fn install_vfs(
        &self,
        reservation: super::Reservation<'_>,
        handle: Arc<Mutex<Handle>>,
        flags: usize,
    ) -> usize {
        let mut slot = super::Slot::new(Kind::RegularFile, flags);
        let object = Arc::get_mut(&mut slot.object).unwrap();
        #[cfg(feature = "record-lock")]
        if let Handle::Regular { data, .. } = &*handle.lock() {
            let inode = data.identity();
            let mut sets = self.lock_sets.lock();
            sets.retain(|_, set| set.strong_count() != 0);
            let set = sets.get(&inode).and_then(|w| w.upgrade()).unwrap_or_else(|| {
                let set = Arc::new(Mutex::new(alloc::vec::Vec::new()));
                sets.insert(inode, Arc::downgrade(&set));
                set
            });
            object.records = Some(set);
        }
        object.vfs = Some(handle);
        reservation.publish(slot)
    }

    pub(crate) fn dup_vfs(&self, fd: i32) -> isize {
        let mut table = self.table.lock();
        let limit = table.limit as usize;
        let Some(object) = table.live(fd) else {
            return -9;
        };
        if object.vfs.is_none() {
            return -22;
        }
        table.entries.dup_lowest(fd as usize, 3..limit, |object| super::Slot {
            object,
            cloexec: false,
            #[cfg(feature = "epoll")]
            interests: None,
            #[cfg(feature = "disk-file")]
            closing: None,
        }).map_or(-24, |n| n as isize)
    }

    pub fn vfs_syscall(
        &self,
        space: &VmSpace,
        _memory: &Mutex<super::super::Memory>,
        number: usize,
        [a, b, c, d]: [usize; 4],
    ) -> Option<isize> {
        #[cfg(not(feature = "file-write"))]
        if matches!(number, 77 | 87 | 91 | 93 | 263) {
            return Some(-30);
        }
        let result = match number {
            #[cfg(feature = "redis-aof")]
            83 => with_path(space, a, |path| {
                let resolved = self.resolve_at(-100, path)?;
                if directory(&resolved).is_some() { return Err(-17); }
                #[cfg(feature = "redis-aof-default")]
                {
                    let mask = self.umask.load(core::sync::atomic::Ordering::Acquire) as u16;
                    storage::mkdir(file_name(&resolved)?, b as u16 & !mask & 0o777)
                }
                #[cfg(not(feature = "redis-aof-default"))]
                Err(-95)
            }),
            #[cfg(feature = "static-assets")]
            83 => with_path(space, a, |path| {
                Err(if directory(path).is_some() { -17 } else { -30 })
            }),

            2 => {
                let path = match UserPath::read(space, a) {
                    Ok(path) => path,
                    Err(error) => return Some(error),
                };
                if let Ok(name) = path.as_str()
                    && !name.starts_with('/')
                {
                    return Some(self.resolve_at(-100, name)
                        .and_then(|resolved| self.open_vfs(&resolved, b, c))
                        .map_or_else(|err| err, |fd| fd as isize));
                }
                if !path
                    .as_str()
                    .is_ok_and(|path| path == "/volume" || path.starts_with("/volume/"))
                {
                    return None;
                }
                path.as_str().and_then(|path| self.open_vfs(path, b, c))
            }

            257 => with_path(space, b, |path| {
                let path = self.resolve_at(a as i32, path)?;
                self.open_vfs(&path, c, d)
            }),
            4 | 6 => with_path(space, a, |path| self.stat_at(-100, path, 0, space, b)),
            262 => with_path(space, b, |path| {
                self.stat_at(a as i32, path, d as u32, space, c)
            }),
            263 => match writeback::removal(c as u32) {
                Some(Removal::File) => with_path(space, b, |path| self.unlink_at(a as i32, path)),
                Some(Removal::Directory) => Err(-95),
                None => Err(-22),
            },
            #[cfg(feature = "disk-file")]
            76 => with_path(space, a, |path| {
                writeback::truncate_length(b as isize, MAX_FILE_SIZE).map_err(|error| match error {
                    LengthError::Negative => -22isize,
                    LengthError::TooLarge => -27isize,
                })?;
                let path = self.resolve_at(-100, path)?;
                // O_WRONLY without O_CREAT or O_TRUNC: acquire and authorize
                // the same object before changing it. No fd is published.
                let handle = self.vfs.lock().open(&path, 1, 0)?;
                match handle {
                    Handle::Regular { mut data, .. } => data.set_len(b).map(|()| 0),
                    Handle::Directory(_) => Err(-21),
                }
            }),
            #[cfg(feature = "disk-file")]
            82 => with_path(space, a, |from| with_path(space, b, |to| {
                let from = self.resolve_at(-100, from)?;
                let to = self.resolve_at(-100, to)?;
                self.vfs.lock().rename(file_name(&from)?, file_name(&to)?)
            })),
            87 => with_path(space, a, |path| self.unlink_at(-100, path)),
            5 | 8 | 72 | 74 | 75 | 77 | 91 | 93 | 306 => {
                if number == 72 && matches!(b, 1..=4) {
                    return None;
                }
                // Linux checks the signed length before fd resolution.
                if number == 77
                    && let Err(error) = writeback::truncate_length(b as isize, MAX_FILE_SIZE)
                {
                    return Some(match error {
                        LengthError::Negative => -22,
                        LengthError::TooLarge => -27,
                    });
                }
                let Some(object) = self.pin(a as i32) else {
                    return Some(-9);
                };
                let Some(file) = &object.vfs else {
                    return if number == 72 {
                        Some(object.flags(b, c))
                    } else if number == 8 {
                        Some(-29)
                    } else {
                        Some(-22)
                    };
                };
                if number == 8 {
                    return Some(file.lock().seek(b, c).map_or_else(|e| e, |n| n as isize));
                }
                #[cfg(feature = "ram-file")]
                if number == 77 {
                    // Pin once. Never hold the handle lock during page retirement:
                    // a lease on the same description may need it in Drop.
                    let mut memory = _memory.lock();
                    let inode = match &*file.lock() {
                        Handle::Regular { data, state, .. } if state.access.writable() => {
                            match data.stat() {
                                Ok(stat) => stat.metadata.inode,
                                Err(e) => return Some(e),
                            }
                        }
                        _ => return Some(-22),
                    };
                    if let Err(e) = memory.revoke_tail(space, inode, b) { return Some(e); }
                    return Some(match &mut *file.lock() {
                        Handle::Regular { data, .. } => data.set_len(b).map_or_else(|e| e, |_| 0),
                        _ => -22,
                    });
                }
                if matches!(number, 74 | 75) {
                    let mode = if number == 74 {
                        SyncMode::Full
                    } else {
                        SyncMode::Data
                    };
                    return Some(self.sync_handle(file, mode).map_or_else(|e| e, |()| 0));
                }
                if number == 306 {
                    return Some(self.sync_vfs().map_or_else(|e| e, |()| 0));
                }
                if number == 5 {
                    let snapshot = file.lock().snapshot();
                    return Some(
                        snapshot
                            .and_then(|stat| write_stat(space, b, stat))
                            .map_or_else(|e| e, |n| n as isize),
                    );
                }
                if number == 72
                    && let Some(cmd) = path_lock::lock_command(b as i32)
                {
                    #[cfg(not(feature = "record-lock"))]
                    return Some(-95);
                    #[cfg(feature = "record-lock")]
                    let access = file.lock().access();
                    #[cfg(feature = "record-lock")]
                    return Some(
                        Handle::record_lock(access, space, cmd, c, self, a as i32, &object)
                            .map_or_else(|e| e, |n| n as isize),
                    );
                }
                let mut guard = file.lock();
                let handle = &mut *guard;
                match number {
                    91 => match handle {
                        Handle::Regular { data, .. } => data.chmod(b as u32).map(|()| 0),
                        Handle::Directory(_) => Err(-1),
                    },
                    77 => match handle {
                        Handle::Regular { data, state, .. } if state.access.writable() => {
                            data.set_len(b).map(|()| 0)
                        }
                        _ => Err(-22),
                    },
                    // SQLite matches an existing journal's owner to the database's owner.
                    93 if unchanged_owner(b) && unchanged_owner(c) => Ok(0),
                    93 => Err(-1),
                    _ => Err(-22),
                }
            }
            _ => Err(-22),
        };
        Some(result.map_or_else(|error| error, |value| value as isize))
    }

    fn unlink_at(&self, fd: i32, path: &str) -> Result<usize, isize> {
        // Preserve the slash for the backend's existence and type checks.
        let base = path.strip_suffix('/').filter(|_| !path.starts_with('/'));
        let mut resolved = self.resolve_at(fd, base.unwrap_or(path))?;
        if base.is_some() {
            resolved.push('/');
        }
        self.vfs.lock().unlink(&resolved)
    }

    fn stat_at(
        &self,
        fd: i32,
        path: &str,
        flags: u32,
        space: &VmSpace,
        address: usize,
    ) -> Result<usize, isize> {
        if !path_lock::valid_stat_flags(flags) {
            return Err(-22);
        }
        let stat = if path.is_empty() && path_lock::empty_allowed(flags) {
            if fd == -100 {
                self.vfs.lock().stat("/volume")?
            } else {
                let object = self.pin(fd).ok_or(-9isize)?;
                object.vfs.as_ref().ok_or(-22isize)?.lock().snapshot()?
            }
        } else {
            let resolved = self.resolve_at(fd, path)?;
            self.vfs.lock().stat(&resolved)?
        };
        // Do not fault on a user address under a table, handle or volume lock.
        write_stat(space, address, stat)
    }

    // This single-volume guest has a fixed cwd of /volume. Relative
    // lookups accept one component and never traverse a parent directory.
    fn resolve_at(&self, fd: i32, path: &str) -> Result<alloc::string::String, isize> {
        use aster_linux_ops::PathBase;
        if path.is_empty() {
            return Err(-2);
        }
        match aster_linux_ops::path_base(fd, path) {
            PathBase::Root => return Ok(path.into()),
            PathBase::Cwd => {}
            PathBase::Directory(fd) => {
                let object = self.pin(fd).ok_or(-9isize)?;
                let Some(handle) = &object.vfs else {
                    return Err(-20);
                };
                match &*handle.lock() {
                    Handle::Directory(meta) if meta.inode == 2 => {}
                    _ => return Err(-20),
                }
            }
        }
        #[cfg(feature = "redis-runtime")]
        let path = {
            if path == "." { return Ok("/volume".into()); }
            path.strip_prefix("./").unwrap_or(path)
        };
        if (!cfg!(feature = "redis-aof-default") && path.contains('/')) || matches!(path, "." | "..") {
            return Err(-2);
        }
        Ok(alloc::format!("/volume/{path}"))
    }

    fn open_vfs(&self, path: &str, flags: usize, mode: usize) -> Result<usize, isize> {
        let reserved = self.reserve()?;
        let handle = self.vfs.lock().open(
            path,
            flags,
            u32::from(aster_linux_ops::creation_mode(mode as u16, {
                #[cfg(any(feature = "static-assets", feature = "redis-runtime"))]
                let mask = self.umask.load(core::sync::atomic::Ordering::Acquire) as u16;
                #[cfg(not(any(feature = "static-assets", feature = "redis-runtime")))]
                let mask = 0o022;
                mask
            })),
        )?;
        Ok(self.install_vfs(
            reserved,
            Arc::new(Mutex::new(handle)),
            flags,
        ))
    }

    fn sync_handle(&self, file: &Mutex<Handle>, mode: SyncMode) -> Result<(), isize> {
        let mut guard = file.lock();
        match &mut *guard {
            Handle::Regular { data, .. } => {
                writeback::synchronize(mode, storage::FILE_SYNC, -95, |target| {
                    let Target::File(effective) = target else {
                        return Err(-95);
                    };
                    data.sync(effective)
                })
            }
            Handle::Directory(_) => {
                // Volume sync snapshots all handles, including this one.
                drop(guard);
                writeback::synchronize(mode, storage::DIRECTORY_SYNC, -95, |target| {
                    if target != Target::Volume {
                        return Err(-95);
                    }
                    self.sync_vfs()
                })
            }
        }
    }

    fn sync_vfs(&self) -> Result<(), isize> {
        #[cfg(feature = "disk-file")]
        self.flush_vfs_files()?;
        self.vfs.lock().sync()
    }

    #[cfg(feature = "disk-file")]
    fn flush_vfs_files(&self) -> Result<(), isize> {
        // Snapshot membership, then serialize each handle outside the table.
        let handles: alloc::vec::Vec<_> = {
            let table = self.table.lock();
            table
                .entries
                .idxes_and_items()
                .filter_map(|(_, slot)| slot.object.vfs.clone())
                .collect()
        };
        // Retain every Arc until the snapshot is drained. Identity is the
        // description, never a recycled fd or a newly opened inode number.
        let mut visited = alloc::collections::BTreeSet::new();
        for handle in &handles {
            aster_vfs::writeback::once(
                Arc::as_ptr(handle),
                |key| visited.insert(key),
                || handle.lock().flush_pending(),
            )?;
        }
        Ok(())
    }

    #[cfg(feature = "disk-file")]
    pub fn finish_vfs(&mut self) -> Result<(), isize> {
        self.flush_vfs_files()?;
        let table = self.table.get_mut();
        for fd in 0..table.entries.slots_len() {
            if table.live(fd as i32).is_some_and(|o| o.vfs.is_some()) {
                drop(table.entries.detach(fd, ()));
            }
        }
        self.vfs.get_mut().finish()
    }
}

#[cfg(feature = "record-lock")]
pub(super) type Records = Mutex<alloc::vec::Vec<((usize, usize), i16)>>;

impl Handle {
    #[cfg(feature = "disk-file")]
    pub(super) fn flush_pending(&mut self) -> Result<(), isize> {
        if let Self::Regular { data, .. } = self {
            data.flush_pending()?;
        }
        Ok(())
    }

    fn access(&self) -> Access {
        match self {
            Self::Directory(_) => Access::Read,
            Self::Regular { state, .. } => state.access,
        }
    }

    // F_SETFL and FIONBIO must mutate the same open description across dup.
    pub(super) fn set_status(&mut self, flags: usize) -> Result<usize, isize> {
        let Self::Regular { state, .. } = self else {
            return Err(-22);
        };
        if flags & APPEND != 0 {
            #[cfg(feature = "disk-file")]
            storage::require_direct()?;
            #[cfg(not(feature = "disk-file"))]
            return Err(-95);
        }
        if flags & !(APPEND | NONBLOCK | LARGEFILE | 3) != 0 {
            return Err(-22);
        }
        state.flags = flags & (NONBLOCK | APPEND);
        Ok(0)
    }

    pub(super) fn status(&self) -> usize {
        self.access() as usize | match self {
            Self::Regular { state, .. } => state.flags,
            _ => 0,
        }
    }

    fn transfer(
        &mut self,
        write: bool,
        space: &VmSpace,
        address: usize,
        count: usize,
        explicit: Option<usize>,
    ) -> Result<usize, isize> {
        let Self::Regular {
            data,
            state,
            position,
        } = self
        else {
            return Err(-21);
        };
        let plan = aster_file::regular::Access {
            path_only: false,
            readable: state.access.readable(),
            writable: state.access.writable(),
        }.plan(write, explicit, true).ok_or(-9isize)?;
        if count == 0 {
            return Ok(0);
        }
        #[cfg(not(feature = "file-write"))]
        if write { return Err(-30); }
        #[cfg(feature = "disk-file")]
        if write && state.flags & APPEND != 0 {
            let mut bytes = [0u8; 4096];
            let limit = count.min(bytes.len());
            let mut reader = space.reader(address, limit).map_err(|_| -14isize)?;
            let n = copied(reader.read_fallible(&mut VmWriter::from(&mut bytes[..limit])))
                .map_err(|_| -14isize)?;
            let end = data.append(&bytes[..n])?;
            if explicit.is_none() {
                position.set(end, || -75isize)?;
            }
            return Ok(n);
        }
        let operation = |offset: usize| {
            let mut bytes = [0u8; 4096];
            let limit = count.min(bytes.len());
            #[cfg(feature = "file-write")]
            if write {
                check_size(offset.checked_add(count).ok_or(-27isize)?)?;
                let mut reader = space.reader(address, limit).map_err(|_| -14isize)?;
                let n = copied(reader.read_fallible(&mut VmWriter::from(&mut bytes[..limit])))
                    .map_err(|_| -14isize)?;
                data.write_at(offset, &bytes[..n])?;
                return Ok(n);
            }
            let n = data.read_at(offset, &mut bytes[..limit])?;
            if n == 0 {
                return Ok(0);
            }
            let mut writer = space.writer(address, n).map_err(|_| -14isize)?;
            // Keep the backend transaction and progress boundary at 4 KiB.
            // Vary only the number of fallible copies to userspace.
            let batch = if cfg!(feature = "small-batch") { 1024 } else { 4096 };
            let mut done = 0;
            for chunk in bytes[..n].chunks(batch) {
                match copied(writer.write_fallible(&mut VmReader::from(chunk))) {
                    Ok(m) => {
                        done += m;
                        if m < chunk.len() { break; }
                    }
                    Err(_) if done > 0 => break,
                    Err(_) => return Err(-14),
                }
            }
            Ok(done)
        };
        plan.run(operation, |op| position.transfer(count, None, || -75isize, op))
    }

    // Same offset arithmetic as InodeHandle::do_seek_util. The open
    // description lock protects both the old value and the commit.
    fn seek(&mut self, offset: usize, whence: usize) -> Result<usize, isize> {
        let Self::Regular { data, position, .. } = self else { return Err(-29); };
        let next = match whence {
            0 => offset,
            1 => position.get().wrapping_add_signed(offset as isize),
            2 => data.stat()?.size.wrapping_add_signed(offset as isize),
            _ => return Err(-22),
        };
        position.set(next, || -22)
    }

    fn snapshot(&self) -> Result<Stat, isize> {
        match self {
            Self::Directory(metadata) => Ok(Stat {
                metadata: *metadata,
                size: 0,
                links: 2,
            }),
            Self::Regular { data, .. } => data.stat(),
        }
    }

    #[cfg(feature = "record-lock")]
    fn record_lock(
        access: Access,
        space: &VmSpace,
        command: LockCommand,
        address: usize,
        files: &Files,
        fd: i32,
        object: &Arc<super::Object>,
    ) -> Result<usize, isize> {
        let mut reader = space.reader(address, 32).map_err(|_| -14isize)?;
        let header = reader.read_val::<[i16; 2]>().map_err(|_| -14isize)?;
        let _padding = reader.read_val::<u32>().map_err(|_| -14isize)?;
        let [start, length] = reader.read_val::<[i64; 2]>().map_err(|_| -14isize)?;
        let [kind, whence] = header;
        // This image only advertises SEEK_SET record locks.
        if whence != 0 || !(0..=2).contains(&kind) || (command == LockCommand::Query && kind == 2) {
            return Err(-22);
        }
        let range = path_lock::lock_range(0, start, length).map_err(|e| match e {
            RangeError::Invalid => -22isize,
            RangeError::Overflow => -75isize,
        })?;
        if command == LockCommand::Query {
            // POSIX record locks are process-owned. This image has one process.
            space
                .writer(address, 2)
                .and_then(|mut writer| writer.write_val(&2i16))
                .map_err(|_| -14isize)?;
        } else {
            if !path_lock::can_set_lock(kind as u16, access.readable(), access.writable()) {
                return Err(-9);
            }
            let mut records = object.records.as_ref().ok_or(-9isize)?.lock();
            // Serialize with the detached slot callback. Never redirect to
            // another description on a recycled fd.
            if !files.pin(fd).is_some_and(|live| Arc::ptr_eq(&live, object)) {
                return Err(-9);
            }
            let mut next = alloc::vec::Vec::new();
            next.try_reserve(records.len() + 2).map_err(|_| -12isize)?;
            for &(old, ty) in records.iter() {
                for part in aster_vfs::record::subtract(range, old).into_iter().flatten() {
                    next.push((part, ty));
                }
            }
            if kind != 2 { next.push((range, kind)); }
            next.sort_unstable_by_key(|item| item.0.0);
            next.dedup_by(|b, a| {
                if a.1 != b.1 || a.0.1 != b.0.0 { return false; }
                a.0.1 = b.0.1;
                true
            });
            *records = next;
        }
        Ok(0)
    }
}

struct UserPath {
    bytes: [u8; 264],
    len: usize,
}

impl UserPath {
    fn read(space: &VmSpace, address: usize) -> Result<Self, isize> {
        let mut bytes = [0u8; 264];
        let mut reader = space.reader(address, bytes.len()).map_err(|_| -14isize)?;
        for (len, byte) in bytes.iter_mut().enumerate() {
            *byte = reader.read_val::<u8>().map_err(|_| -14isize)?;
            if *byte == 0 {
                return Ok(Self { bytes, len });
            }
        }
        Err(-36)
    }

    fn as_str(&self) -> Result<&str, isize> {
        core::str::from_utf8(&self.bytes[..self.len]).map_err(|_| -22)
    }
}

fn with_path(
    space: &VmSpace,
    address: usize,
    operation: impl FnOnce(&str) -> Result<usize, isize>,
) -> Result<usize, isize> {
    operation(UserPath::read(space, address)?.as_str()?)
}

fn directory(path: &str) -> Option<Metadata> {
    let inode = match path {
        "/" => 1,
        "/volume" | "/volume/" => 2,
        _ => return None,
    };
    Some(Metadata {
        inode,
        mode: 0o40755,
    })
}

fn directory_at(path: &str) -> Result<Option<Metadata>, isize> {
    if let Some(meta) = directory(path) { return Ok(Some(meta)); }
    #[cfg(feature = "redis-aof-default")]
    if let Some(tail) = path.strip_prefix("/volume/") {
        if !tail.contains('/') {
            return match storage::child(file_name(path)?) {
                Ok(meta) => Ok(Some(meta)),
                Err(-2 | -20) => Ok(None),
                Err(e) => Err(e),
            };
        }
    }
    Ok(None)
}

fn file_name(path: &str) -> Result<&str, isize> {
    use aster_vfs::path::{check_name, component, lookup};
    let relative = path.strip_prefix('/').ok_or(-2isize)?;
    let (mount, tail, slash) = component(relative);
    let root = lookup(mount, || Ok(()), || Err(-2isize), || Err(-2isize), |name| {
        if name != "volume" { return Err(-2isize); }
        directory("/volume").ok_or(-2isize)
    })?;
    if !slash || tail.is_empty() { return Err(-21); }
    let (leaf, _, nested) = component(tail);
    #[cfg(not(feature = "redis-aof-default"))]
    if nested { return Err(-2); }
    // One trusted owner and one immutable directory. Parent traversal is denied.
    lookup(leaf, || {
        if root.mode & 0o100 != 0 { Ok(()) } else { Err(-13isize) }
    }, || Err(-21), || Err(-21), |name| check_name(name, 255, -36))?;
    #[cfg(feature = "redis-aof-default")]
    if nested {
        // No directory removal or chmod. Restrict nested access to
        // owner-writable, searchable directories on this single-owner volume.
        let (parent, child) = tail.split_once('/').ok_or(-2isize)?;
        if parent.is_empty() || matches!(parent, "." | "..") { return Err(-2); }
        let dir = storage::child(&alloc::format!("/{parent}"))?;
        if dir.mode & 0o300 != 0o300 { return Err(-13); }
        if child.is_empty() || child.contains('/') || matches!(child, "." | "..") { return Err(-2); }
        check_name(child, 255, -36isize)?;
    }
    Ok(&path[path.len() - tail.len() - 1..])
}

fn write_stat(space: &VmSpace, address: usize, stat: Stat) -> Result<usize, isize> {
    let stat = path_lock::Stat64 {
        dev: 1,
        ino: stat.metadata.inode,
        links: stat.links,
        mode: stat.metadata.mode,
        uid: OWNER,
        gid: OWNER,
        size: stat.size as u64,
        block_size: 4096,
        blocks: stat.size.div_ceil(512) as u64,
        ..Default::default()
    }
    .x86_64();
    space
        .writer(address, size_of_val(&stat))
        .and_then(|mut writer| writer.write_val(&stat))
        .map_err(|_| -14isize)?;
    Ok(0)
}

fn unchanged_owner(id: usize) -> bool {
    matches!(id as u32, OWNER | u32::MAX)
}

fn check_size(size: usize) -> Result<(), isize> {
    if size > MAX_FILE_SIZE {
        Err(-27)
    } else {
        Ok(())
    }
}

#[cfg(all(feature = "file-map", not(feature = "disk-file")))]
struct CacheLease {
    inode: u64,
    handle: Arc<Mutex<Handle>>,
    offset: usize,
}

#[cfg(all(feature = "file-map", not(feature = "disk-file")))]
impl super::super::memory::Lease for CacheLease {
    fn shared_key(&self) -> Option<(u64, usize)> { Some((self.inode, self.offset)) }
    fn sync(&self) -> Result<(), isize> {
        let mut handle = self.handle.lock();
        let Handle::Regular { data, .. } = &mut *handle else { return Err(-5) };
        data.flush_page(self.offset, false)
    }
}

#[cfg(all(feature = "file-map", not(feature = "disk-file")))]
impl Drop for CacheLease {
    fn drop(&mut self) {
        if let Handle::Regular { data, .. } = &mut *self.handle.lock() {
            // On writeback failure the cache remains authoritative and retryable.
            let _ = data.flush_page(self.offset, true);
        }
    }
}

#[cfg(feature = "file-map")]
pub(super) fn mapping(handle: &Arc<Mutex<Handle>>, offset: usize, size: usize, shared: bool, write: bool)
    -> Result<alloc::vec::Vec<super::super::memory::Page>, isize>
{
    use super::super::{PAGE, memory::Page};
    use ostd::mm::{FrameAllocOptions, UFrame, VmIo};
    let mut pages = alloc::vec::Vec::new();
    pages.try_reserve_exact(size.div_ceil(PAGE)).map_err(|_| -12isize)?;
    // Declare guard after pages so partial acquisition releases the lock before Drop.
    let mut guard = handle.lock();
    let Handle::Regular { data, state, .. } = &mut *guard else { return Err(-19) };
    let may_write = aster_vm_abi::may_write(state.access.readable(), state.access.writable(),
        shared, write).map_err(|_| -13isize)?;
    let stat = data.stat()?;
    if offset + size > stat.size { return Err(-22); }
    #[cfg(feature = "disk-file")]
    if shared { return Err(-95); }
    for rel in (0..size).step_by(PAGE) {
        let page = aster_vm_abi::fetch(offset, rel, |at| {
            #[cfg(all(feature = "file-map", not(feature = "disk-file")))]
            if shared {
                let frame = data.acquire_page(at)?;
                return Ok(Page {
                    frame, may_write,
                    lease: Some(Arc::new(CacheLease { inode: stat.metadata.inode, handle: handle.clone(), offset: at })),
                });
            }
            // Private mapping is an eager copy with no writeback authority.
            let frame: UFrame = FrameAllocOptions::new().alloc_frame().map_err(|_| -12isize)?.into();
            let mut bytes = [0u8; PAGE];
            let got = data.read_at(at, &mut bytes)?;
            if got < (size - rel).min(PAGE) { return Err(-5); }
            frame.write_bytes(0, &bytes).map_err(|_| -5isize)?;
            Ok(Page { frame, may_write, lease: None })
        }, || -75isize)?;
        pages.push(page);
    }
    Ok(pages)
}
