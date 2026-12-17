// SPDX-License-Identifier: MPL-2.0

use alloc::sync::Arc;

use ostd::{
    mm::{FallibleVmRead, FallibleVmWrite, VmReader, VmSpace, VmWriter},
    sync::Mutex,
};

use super::{CLOEXEC, Files, Kind};

#[cfg_attr(feature = "sqlite-ext2", path = "sqlite_ext2.rs")]
#[cfg_attr(not(feature = "sqlite-ext2"), path = "sqlite_ramfs.rs")]
mod storage;

use storage::File;
#[cfg(feature = "sqlite-ext2")]
pub(crate) fn check_storage() -> Result<(), isize> {
    storage::check_storage()
}
pub(super) use storage::Volume;

const CREATE: usize = 0o100;
const EXCLUSIVE: usize = 0o200;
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
        access: usize,
        position: usize,
    },
}

impl Volume {
    fn open(&mut self, path: &str, flags: usize, mode: u32) -> Result<Handle, isize> {
        let access = flags & 3;
        if access == 3
            || flags
                & !(3 | CREATE | EXCLUSIVE | TRUNCATE | LARGEFILE | DIRECTORY | NOFOLLOW | CLOEXEC)
                != 0
        {
            return Err(-22);
        }
        if let Some(metadata) = directory(path) {
            return if access != 0 || flags & (CREATE | TRUNCATE) != 0 {
                Err(-21)
            } else {
                Ok(Handle::Directory(metadata))
            };
        }
        let name = file_name(path)?;
        let existing = self.lookup(name)?;
        if flags & DIRECTORY != 0 {
            return Err(if existing.is_some() { -20 } else { -2 });
        }
        if flags & TRUNCATE != 0 && access == 0 {
            return Err(-22);
        }
        let mut data = match existing {
            Some(_) if flags & (CREATE | EXCLUSIVE) == (CREATE | EXCLUSIVE) => return Err(-17),
            Some(file) => file,
            None if flags & CREATE != 0 => self.create_file(name, mode)?,
            None => return Err(-2),
        };
        if flags & TRUNCATE != 0 {
            data.set_len(0)?;
        }
        Ok(Handle::Regular {
            data,
            access,
            position: 0,
        })
    }

    fn unlink(&mut self, path: &str) -> Result<usize, isize> {
        self.remove(file_name(path)?)?;
        Ok(0)
    }

    fn stat(&self, path: &str, space: &VmSpace, address: usize) -> Result<usize, isize> {
        if let Some(metadata) = directory(path) {
            return write_stat(space, address, metadata, 0, 2);
        }
        let name = file_name(path)?;
        let stat = self.lookup(name)?.ok_or(-2isize)?.stat()?;
        write_stat(space, address, stat.metadata, stat.size, stat.links)
    }
}

/// Pin the open file under the table lock. Neither the table nor the file
/// stays locked while copying the result to the current user address space.
pub(crate) fn positioned_sqlite(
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
            if let Some(handle) = &object.sqlite {
                return Ok(handle.clone());
            }
            match &object.entry.lock().kind {
                Kind::PipeRead(_) | Kind::PipeWrite(_) => Err(-29),
                _ => Err(-22),
            }
        },
        |handle, start, length| {
            if write {
                let written = handle.lock().write_at(space, address, length, start)?;
                // Close may have flushed this handle before our pinned write.
                // Never acquire the table while holding the object lock.
                #[cfg(feature = "sqlite-ext2")]
                if written != 0 {
                    let attached = {
                        let table = files.table.lock();
                        table
                            .entries
                            .get(fd as usize)
                            .filter(|s| s.closing.is_none())
                            .and_then(|s| s.object.as_ref()?.sqlite.as_ref())
                            .is_some_and(|current| Arc::ptr_eq(current, handle))
                    };
                    if !attached {
                        handle.lock().flush_pending()?;
                    }
                }
                return Ok(written);
            }
            let mut bytes = [0u8; 4096];
            let len = {
                let mut guard = handle.lock();
                let Handle::Regular { data, access, .. } = &mut *guard else {
                    return Err(-21);
                };
                if *access == 1 {
                    return Err(-9);
                }
                if length == 0 {
                    return Ok(0);
                }
                let limit = length.min(bytes.len());
                data.read_at(start, &mut bytes[..limit])?
            };
            if len != 0 {
                space
                    .writer(address, len)
                    .map_err(|_| -14isize)?
                    .write_fallible(&mut VmReader::from(&bytes[..len]))
                    .map_err(|_| -14isize)?;
            }
            Ok(len)
        },
        // This guest has no VFS access-event subscribers.
        |_| {},
    )
}

// A dup shares the open file position. Keep the per-object mutex through
// the fallible copy, so a failed read never advances a shared position.
// The descriptor table is released before touching storage or user pages.
pub(crate) fn read_sqlite(
    object: &super::Object,
    space: &VmSpace,
    address: usize,
    count: usize,
) -> Option<Result<usize, isize>> {
    let handle = object.sqlite.as_ref()?;
    Some((|| {
        let mut guard = handle.lock();
        let Handle::Regular {
            data,
            access,
            position,
        } = &mut *guard
        else {
            return Err(-21);
        };
        if *access == 1 {
            return Err(-9);
        }
        if count == 0 {
            return Ok(0);
        }
        let mut buf = [0u8; 4096];
        let limit = count.min(buf.len());
        let n = data.read_at(*position, &mut buf[..limit])?;
        if n > 0 {
            let next = position.checked_add(n).ok_or(-75isize)?;
            space
                .writer(address, n)
                .map_err(|_| -14isize)?
                .write_fallible(&mut VmReader::from(&buf[..n]))
                .map_err(|_| -14isize)?;
            *position = next;
        }
        Ok(n)
    })())
}

pub(crate) fn handles_syscall(number: usize) -> bool {
    matches!(
        number,
        2 | 4..=6 | 72 | 74 | 75 | 77 | 87 | 91 | 93 | 257 | 262 | 263 | 306
    )
}

impl Files {
    fn install_sqlite(
        reservation: super::Reservation<'_>,
        handle: Arc<Mutex<Handle>>,
        flags: usize,
    ) -> usize {
        let mut slot = super::Slot::new(Kind::Sqlite, flags);
        Arc::get_mut(slot.object.as_mut().unwrap()).unwrap().sqlite = Some(handle);
        reservation.publish(slot)
    }

    pub(crate) fn dup_sqlite(&self, fd: i32) -> isize {
        let Some(object) = self.pin(fd) else {
            return -9;
        };
        let Some(handle) = &object.sqlite else {
            return -22;
        };
        match self.reserve() {
            Ok(reservation) => Self::install_sqlite(reservation, handle.clone(), 0) as isize,
            Err(error) => error,
        }
    }

    pub fn sqlite_syscall(
        &self,
        space: &VmSpace,
        number: usize,
        [a, b, c, d]: [usize; 4],
    ) -> Option<isize> {
        let result = match number {
            2 => {
                let path = match UserPath::read(space, a) {
                    Ok(path) => path,
                    Err(error) => return Some(error),
                };
                if !path
                    .as_str()
                    .is_ok_and(|path| path == "/volume" || path.starts_with("/volume/"))
                {
                    return None;
                }
                path.as_str().and_then(|path| self.open_sqlite(path, b, c))
            }

            257 => with_path(space, b, |path| {
                let path = self.resolve_at(a as i32, path)?;
                self.open_sqlite(&path, c, d)
            }),
            4 | 6 => with_path(space, a, |path| self.sqlite.lock().stat(path, space, b)),
            262 if d & !0x100 == 0 => with_path(space, b, |path| {
                let path = self.resolve_at(a as i32, path)?;
                self.sqlite.lock().stat(&path, space, c)
            }),
            263 if c == 0 => with_path(space, b, |path| {
                let path = self.resolve_at(a as i32, path)?;
                self.sqlite.lock().unlink(&path)
            }),
            87 => with_path(space, a, |path| self.sqlite.lock().unlink(path)),
            5 | 72 | 74 | 75 | 77 | 91 | 93 | 306 => {
                if number == 72 && matches!(b, 1 | 2) {
                    return None;
                }
                let Some(object) = self.pin(a as i32) else {
                    return Some(-9);
                };
                let Some(file) = &object.sqlite else {
                    return if number == 72 {
                        Some(object.flags(b, c))
                    } else {
                        Some(-22)
                    };
                };
                if number == 306 {
                    return Some(self.sync_sqlite().map_or_else(|e| e, |()| 0));
                }
                let mut guard = file.lock();
                let handle = &mut *guard;
                match number {
                    5 => match handle {
                        Handle::Directory(metadata) => write_stat(space, b, *metadata, 0, 2),
                        Handle::Regular { data, .. } => data.stat().and_then(|stat| {
                            write_stat(space, b, stat.metadata, stat.size, stat.links)
                        }),
                    },
                    72 if (5..=7).contains(&b) => handle.lock(space, b, c),
                    72 if b == 3 => Ok(handle.access()),
                    74 | 75 => match handle {
                        Handle::Regular { data, .. } => data.sync().map(|()| 0),
                        Handle::Directory(_) => {
                            drop(guard);
                            self.sync_sqlite().map(|()| 0)
                        }
                    },

                    91 => match handle {
                        Handle::Regular { data, .. } => data.chmod(b as u32).map(|()| 0),
                        Handle::Directory(_) => Err(-1),
                    },
                    77 => match handle {
                        Handle::Regular { data, access, .. } if *access != 0 => {
                            check_size(b).and_then(|()| data.set_len(b).map(|()| 0))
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
                let Some(handle) = &object.sqlite else {
                    return Err(-20);
                };
                match &*handle.lock() {
                    Handle::Directory(meta) if meta.inode == 2 => {}
                    _ => return Err(-20),
                }
            }
        }
        if path.contains('/') || matches!(path, "." | "..") {
            return Err(-2);
        }
        Ok(alloc::format!("/volume/{path}"))
    }

    fn open_sqlite(&self, path: &str, flags: usize, mode: usize) -> Result<usize, isize> {
        let reserved = self.reserve()?;
        let handle = self.sqlite.lock().open(
            path,
            flags,
            u32::from(aster_linux_ops::creation_mode(mode as u16, 0o022)),
        )?;
        Ok(Self::install_sqlite(
            reserved,
            Arc::new(Mutex::new(handle)),
            flags,
        ))
    }

    fn sync_sqlite(&self) -> Result<(), isize> {
        #[cfg(feature = "sqlite-ext2")]
        self.flush_sqlite_files()?;
        self.sqlite.lock().sync()
    }

    #[cfg(feature = "sqlite-ext2")]
    fn flush_sqlite_files(&self) -> Result<(), isize> {
        // Snapshot membership, then serialize each handle outside the table.
        let handles: alloc::vec::Vec<_> = {
            let table = self.table.lock();
            table
                .entries
                .idxes_and_items()
                .filter_map(|(_, slot)| slot.object.as_ref()?.sqlite.clone())
                .collect()
        };
        for handle in handles {
            handle.lock().flush_pending()?;
        }
        Ok(())
    }

    #[cfg(feature = "sqlite-ext2")]
    pub fn finish_sqlite(&mut self) -> Result<(), isize> {
        self.flush_sqlite_files()?;
        let table = self.table.get_mut();
        for fd in 0..table.entries.slots_len() {
            if table.live(fd as i32).is_some_and(|o| o.sqlite.is_some()) {
                table.entries.remove(fd);
            }
        }
        self.sqlite.get_mut().finish()
    }
}

impl Handle {
    #[cfg(feature = "sqlite-ext2")]
    pub(super) fn flush_pending(&mut self) -> Result<(), isize> {
        if let Self::Regular { data, .. } = self {
            data.flush_pending()?;
        }
        Ok(())
    }

    fn access(&self) -> usize {
        match self {
            Self::Directory(_) => 0,
            Self::Regular { access, .. } => *access,
        }
    }

    fn write_at(
        &mut self,
        space: &VmSpace,
        address: usize,
        count: usize,
        offset: usize,
    ) -> Result<usize, isize> {
        let Self::Regular { data, access, .. } = self else {
            return Err(-21);
        };
        if *access == 0 {
            return Err(-9);
        }
        if offset > isize::MAX as usize {
            return Err(-22);
        }
        if count == 0 {
            return Ok(0);
        }
        check_size(offset.checked_add(count).ok_or(-27isize)?)?;
        let mut bytes = [0u8; 4096];
        let len = count.min(bytes.len());
        space
            .reader(address, len)
            .map_err(|_| -14isize)?
            .read_fallible(&mut VmWriter::from(&mut bytes[..len]))
            .map_err(|_| -14isize)?;
        data.write_at(offset, &bytes[..len])?;
        Ok(len)
    }

    fn lock(&self, space: &VmSpace, command: usize, address: usize) -> Result<usize, isize> {
        let mut reader = space.reader(address, 32).map_err(|_| -14isize)?;
        let header = reader.read_val::<[i16; 2]>().map_err(|_| -14isize)?;
        let _padding = reader.read_val::<u32>().map_err(|_| -14isize)?;
        let [start, length] = reader.read_val::<[i64; 2]>().map_err(|_| -14isize)?;
        let [kind, whence] = header;
        if whence != 0
            || start < 0
            || length < 0
            || start.checked_add(length).is_none()
            || !(0..=2).contains(&kind)
        {
            return Err(-22);
        }
        if command == 5 {
            if kind == 2 {
                return Err(-22);
            }
            // POSIX record locks are process-owned. This image has one process.
            space
                .writer(address, 2)
                .and_then(|mut writer| writer.write_val(&2i16))
                .map_err(|_| -14isize)?;
        } else if (kind == 0 && self.access() == 1) || (kind == 1 && self.access() == 0) {
            return Err(-9);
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

fn file_name(path: &str) -> Result<&str, isize> {
    let name = path.strip_prefix("/volume").ok_or(-2isize)?;
    if name.is_empty() || name == "/" {
        return Err(-21);
    }
    let component = name.strip_prefix('/').ok_or(-2isize)?;
    if component.contains('/') {
        return Err(-2);
    }
    if matches!(component, "." | "..") {
        return Err(-21);
    }
    if component.len() > 255 {
        return Err(-36);
    }
    Ok(name)
}

fn write_stat(
    space: &VmSpace,
    address: usize,
    metadata: Metadata,
    size: usize,
    links: u64,
) -> Result<usize, isize> {
    // x86-64 Linux struct stat ABI, including zeroed timestamps and padding.
    let mut stat = [0u64; 18];
    stat[..4].copy_from_slice(&[
        1,
        metadata.inode,
        links,
        u64::from(metadata.mode) | (u64::from(OWNER) << 32),
    ]);
    stat[4] = u64::from(OWNER);
    stat[6..9].copy_from_slice(&[size as u64, 4096, size.div_ceil(512) as u64]);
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
