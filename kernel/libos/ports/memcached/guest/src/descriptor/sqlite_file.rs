// SPDX-License-Identifier: MPL-2.0

use alloc::{collections::BTreeMap, string::String};

use aster_libos::files::ramfs::{Error, File, SharedRamFs};
use ostd::mm::{FallibleVmRead, FallibleVmWrite, VmReader, VmSpace, VmWriter};

use super::{CLOEXEC, Files, Kind};

static RAMFS: SharedRamFs = SharedRamFs::new();

const CREATE: usize = 0o100;
const EXCLUSIVE: usize = 0o200;
const TRUNCATE: usize = 0o1000;
const LARGEFILE: usize = 0o100000;
const DIRECTORY: usize = 0o200000;
const NOFOLLOW: usize = 0o400000;
const AT_FDCWD: i32 = -100;
const OWNER: u32 = 1000;
const MAX_FILE_SIZE: usize = 64 * 1024 * 1024;
const MAX_FILES: usize = 32;

pub(super) struct Volume {
    files: BTreeMap<String, Metadata>,
    next_inode: u64,
}

#[derive(Clone, Copy)]
pub(super) struct Metadata {
    inode: u64,
    mode: u32,
}

pub(super) enum Handle {
    Directory(Metadata),
    Regular {
        metadata: Metadata,
        data: File<'static>,
        access: usize,
    },
}

impl Volume {
    pub(super) fn new() -> Self {
        Self {
            files: BTreeMap::new(),
            next_inode: 3,
        }
    }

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
        if flags & DIRECTORY != 0 {
            return Err(if self.files.contains_key(name) {
                -20
            } else {
                -2
            });
        }
        if flags & TRUNCATE != 0 && access == 0 {
            return Err(-22);
        }
        let (metadata, mut data) = if let Some(&metadata) = self.files.get(name) {
            if flags & (CREATE | EXCLUSIVE) == (CREATE | EXCLUSIVE) {
                return Err(-17);
            }
            (metadata, RAMFS.open(name).map_err(errno)?)
        } else {
            if flags & CREATE == 0 {
                return Err(-2);
            }
            if self.files.len() >= MAX_FILES {
                return Err(-28);
            }
            let inode = self.next_inode;
            let next_inode = inode.checked_add(1).ok_or(-28isize)?;
            let metadata = Metadata {
                inode,
                mode: 0o100000 | (mode & 0o777),
            };
            let data = RAMFS.create(name).map_err(errno)?;
            self.files.insert(String::from(name), metadata);
            self.next_inode = next_inode;
            (metadata, data)
        };
        if flags & TRUNCATE != 0 {
            data.set_len(0).map_err(errno)?;
        }
        Ok(Handle::Regular {
            metadata,
            data,
            access,
        })
    }

    fn unlink(&mut self, path: &str) -> Result<usize, isize> {
        let name = file_name(path)?;
        RAMFS.unlink_file(name).map_err(errno)?;
        self.files.remove(name);
        Ok(0)
    }

    fn stat(&self, path: &str, space: &VmSpace, address: usize) -> Result<usize, isize> {
        if let Some(metadata) = directory(path) {
            return write_stat(space, address, metadata, 0, 2);
        }
        let name = file_name(path)?;
        let &metadata = self.files.get(name).ok_or(-2isize)?;
        let size = RAMFS.open(name).map_err(errno)?.size();
        write_stat(space, address, metadata, size, 1)
    }
}

pub(crate) fn handles_syscall(number: usize) -> bool {
    matches!(
        number,
        2 | 4..=6 | 17 | 18 | 72 | 74 | 75 | 77 | 87 | 93 | 257 | 262 | 263
    )
}

impl Files {
    pub fn sqlite_syscall(
        &mut self,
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
            257 | 262 | 263 if a as i32 != AT_FDCWD => Err(-9),
            257 => with_path(space, b, |path| self.open_sqlite(path, c, d)),
            4 | 6 => with_path(space, a, |path| self.sqlite.stat(path, space, b)),
            262 if d & !0x100 == 0 => with_path(space, b, |path| self.sqlite.stat(path, space, c)),
            263 if c == 0 => with_path(space, b, |path| self.sqlite.unlink(path)),
            87 => with_path(space, a, |path| self.sqlite.unlink(path)),
            5 | 17 | 18 | 72 | 74 | 75 | 77 | 93 => {
                let Some(entry) = self.entries.get_mut(&(a as i32)) else {
                    return if number == 72 { None } else { Some(-9) };
                };
                let Kind::Sqlite(handle) = &mut entry.kind else {
                    return if number == 72 { None } else { Some(-22) };
                };
                match number {
                    5 => match handle {
                        Handle::Directory(metadata) => write_stat(space, b, *metadata, 0, 2),
                        Handle::Regular { metadata, data, .. } => {
                            let linked = self
                                .sqlite
                                .files
                                .values()
                                .any(|item| item.inode == metadata.inode);
                            write_stat(space, b, *metadata, data.size(), u64::from(linked))
                        }
                    },
                    17 | 18 => handle.transfer(space, b, c, d, number == 18),
                    72 if (5..=7).contains(&b) => handle.lock(space, b, c),
                    72 if b == 3 => Ok(handle.access()),
                    72 if b == 1 || b == 2 => return None,
                    74 | 75 => Ok(0),
                    77 => match handle {
                        Handle::Regular { data, access, .. } if *access != 0 => {
                            check_size(b).and_then(|()| data.set_len(b).map(|()| 0).map_err(errno))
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

    fn open_sqlite(&mut self, path: &str, flags: usize, mode: usize) -> Result<usize, isize> {
        let fd = self.free_slots(3).next().ok_or(-24isize)?;
        let handle = self.sqlite.open(path, flags, mode as u32)?;
        self.insert_at(fd, Kind::Sqlite(handle), flags);
        Ok(fd as usize)
    }
}

impl Handle {
    fn access(&self) -> usize {
        match self {
            Self::Directory(_) => 0,
            Self::Regular { access, .. } => *access,
        }
    }

    fn transfer(
        &mut self,
        space: &VmSpace,
        address: usize,
        count: usize,
        offset: usize,
        write: bool,
    ) -> Result<usize, isize> {
        let Self::Regular { data, access, .. } = self else {
            return Err(-21);
        };
        if (*access == 0 && write) || (*access == 1 && !write) {
            return Err(-9);
        }
        if offset > isize::MAX as usize {
            return Err(-22);
        }
        if count == 0 {
            return Ok(0);
        }
        if write {
            check_size(offset.checked_add(count).ok_or(-27isize)?)?;
        }
        // Bound the staging buffer and permit a short transfer for larger requests.
        let mut bytes = [0u8; 4096];
        let len = count.min(bytes.len());
        if write {
            space
                .reader(address, len)
                .map_err(|_| -14isize)?
                .read_fallible(&mut VmWriter::from(&mut bytes[..len]))
                .map_err(|_| -14isize)?;
            data.write_at(offset, &bytes[..len]).map_err(errno)?;
            Ok(len)
        } else {
            let len = data.read_at(offset, &mut bytes[..len]);
            if len != 0 {
                space
                    .writer(address, len)
                    .map_err(|_| -14isize)?
                    .write_fallible(&mut VmReader::from(&bytes[..len]))
                    .map_err(|_| -14isize)?;
            }
            Ok(len)
        }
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
