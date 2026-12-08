// SPDX-License-Identifier: MPL-2.0

//! Common operations on regular files in native applications.

/// Errors reported by a regular file backend.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The requested file or a parent directory does not exist.
    NotFound,
    /// Removal requires all handles to the file to be closed.
    Busy,
    /// The backing device could not complete an I/O operation.
    Io,
    #[cfg(feature = "ramfs")]
    RamFs(aster_ramfs::Error),
    #[cfg(feature = "ext2")]
    Ext2(aster_ext2::Error),
}

pub type Result<T> = core::result::Result<T, Error>;

/// Regular file operations on absolute paths under existing directories.
///
/// Handles may coexist. Removing a file with live handles returns
/// `Error::Busy`. Each backend supplies its own persistence guarantees.
pub trait FileSystem {
    type File<'a>: File
    where
        Self: 'a;

    fn open(&self, path: &str) -> Result<Self::File<'_>>;
    fn create(&self, path: &str) -> Result<Self::File<'_>>;
    fn remove(&self, path: &str) -> Result<()>;
}

/// An open regular file.
pub trait File {
    /// Returns the current size in bytes.
    fn size(&mut self) -> Result<usize>;

    /// Changes the size in bytes. Newly visible bytes read as zero.
    fn set_len(&mut self, size: usize) -> Result<()>;

    /// Synchronizes the file according to the backend's persistence contract.
    fn sync(&self) -> Result<()>;

    /// Reads up to the buffer length. At EOF, returns zero.
    fn read_at(&mut self, offset: usize, output: &mut [u8]) -> Result<usize>;

    /// Writes all bytes at the given offset on success.
    fn write_at(&mut self, offset: usize, input: &[u8]) -> Result<()>;
}

#[cfg(feature = "ramfs")]
impl From<aster_ramfs::Error> for Error {
    fn from(error: aster_ramfs::Error) -> Self {
        match error {
            aster_ramfs::Error::NotFound => Self::NotFound,
            aster_ramfs::Error::Busy => Self::Busy,
            _ => Self::RamFs(error),
        }
    }
}

#[cfg(feature = "ramfs")]
impl FileSystem for aster_ramfs::SharedRamFs {
    type File<'a> = aster_ramfs::File<'a>;

    fn open(&self, path: &str) -> Result<Self::File<'_>> {
        Ok(self.open(path)?)
    }

    fn create(&self, path: &str) -> Result<Self::File<'_>> {
        Ok(self.create(path)?)
    }

    fn remove(&self, path: &str) -> Result<()> {
        Ok(self.remove_file(path)?)
    }
}

#[cfg(feature = "ramfs")]
impl File for aster_ramfs::File<'_> {
    fn size(&mut self) -> Result<usize> {
        Ok(aster_ramfs::File::size(self))
    }

    fn set_len(&mut self, size: usize) -> Result<()> {
        Ok(aster_ramfs::File::set_len(self, size)?)
    }

    fn sync(&self) -> Result<()> {
        Ok(())
    }

    fn read_at(&mut self, offset: usize, output: &mut [u8]) -> Result<usize> {
        Ok(aster_ramfs::File::read_at(self, offset, output))
    }

    fn write_at(&mut self, offset: usize, input: &[u8]) -> Result<()> {
        Ok(aster_ramfs::File::write_at(self, offset, input)?)
    }
}

#[cfg(feature = "ext2")]
impl From<aster_ext2::Error> for Error {
    fn from(error: aster_ext2::Error) -> Self {
        match error {
            aster_ext2::Error::NotFound => Self::NotFound,
            aster_ext2::Error::Io => Self::Io,
            aster_ext2::Error::Busy => Self::Busy,
            _ => Self::Ext2(error),
        }
    }
}

/// A mounted ext2 filesystem with a source of Unix timestamps for mutations.
#[cfg(feature = "ext2")]
pub struct Ext2 {
    filesystem: aster_ext2::SharedExt2,
    unix_time_secs: fn() -> u32,
}

#[cfg(feature = "ext2")]
impl Ext2 {
    pub fn new(filesystem: aster_ext2::Ext2, unix_time_secs: fn() -> u32) -> Self {
        Self {
            filesystem: aster_ext2::SharedExt2::new(filesystem),
            unix_time_secs,
        }
    }

    /// Flushes the underlying block device.
    pub fn sync(&self) -> Result<()> {
        Ok(self.filesystem.sync()?)
    }

    /// Releases the ext2 mount and completes its clean shutdown.
    pub fn unmount(self) -> Result<()> {
        Ok(self.filesystem.unmount()?)
    }

    /// Renames a regular file within its directory, replacing a closed regular file.
    pub fn rename_file(&self, source: &str, destination: &str) -> Result<()> {
        Ok(self
            .filesystem
            .rename_file(source, destination, (self.unix_time_secs)())?)
    }
}

#[cfg(feature = "ext2")]
/// A regular file on the ext2 backend.
pub struct Ext2File<'a> {
    file: aster_ext2::SharedFile<'a>,
    unix_time_secs: fn() -> u32,
}

#[cfg(feature = "ext2")]
impl FileSystem for Ext2 {
    type File<'a> = Ext2File<'a>;

    fn open(&self, path: &str) -> Result<Self::File<'_>> {
        Ok(Ext2File {
            file: self.filesystem.open(path)?,
            unix_time_secs: self.unix_time_secs,
        })
    }

    fn create(&self, path: &str) -> Result<Self::File<'_>> {
        let unix_time_secs = self.unix_time_secs;
        Ok(Ext2File {
            file: self.filesystem.create(path, unix_time_secs())?,
            unix_time_secs,
        })
    }

    fn remove(&self, path: &str) -> Result<()> {
        Ok(self.filesystem.remove_file(path, (self.unix_time_secs)())?)
    }
}

#[cfg(feature = "ext2")]
impl File for Ext2File<'_> {
    fn size(&mut self) -> Result<usize> {
        Ok(self.file.size()?)
    }

    fn set_len(&mut self, size: usize) -> Result<()> {
        Ok(self.file.set_len(size, (self.unix_time_secs)())?)
    }

    fn sync(&self) -> Result<()> {
        Ok(self.file.sync()?)
    }

    fn read_at(&mut self, offset: usize, output: &mut [u8]) -> Result<usize> {
        Ok(self.file.read_at(offset, output)?)
    }

    fn write_at(&mut self, offset: usize, input: &[u8]) -> Result<()> {
        Ok(self.file.write_at(offset, input, (self.unix_time_secs)())?)
    }
}
