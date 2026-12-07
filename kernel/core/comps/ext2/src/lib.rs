// SPDX-License-Identifier: MPL-2.0

//! Writable ext2 regular files on an exclusively attached block volume.
//!
//! Supports clean dynamic-revision volumes with 4 KiB blocks, FILETYPE entries,
//! no compatible feature bits and optional sparse-super and large-file bits.
//! The primary group descriptor table must fit in one block.
//! Writable mounts verify that allocated ordinary inodes use
//! supported block maps, have zero flags and own disjoint blocks.
//! Regular files support direct, singly indirect, and doubly indirect blocks.
//! Their logical size is limited to 2 GiB minus one byte.
//! Directories use direct blocks only.
//! Paths are absolute and contain ordinary names, with no symlink traversal.
//! Access is intended for a trusted native application on a dedicated disk.
//! The caller must exclude other writers, including partition aliases.
//!
//! Successful mutations include a device flush. An interrupted write may
//! require offline e2fsck. Once a device write has been attempted, a failed commit fences the mount.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod edit;
mod layout;
mod shared;

use alloc::{sync::Arc, vec, vec::Vec};

use aster_block::{BlockDevice, bio::BioStatus};
use ostd::{mm::VmIo, sync::Mutex};
pub use shared::{SharedExt2, SharedFile};

use self::{
    edit::{Edit, WriteOrder},
    layout::{BLOCK, DIRECTORY, Layout, MAX_FILE_SIZE, REGULAR, ROOT},
};

/// Errors returned by native filesystem operations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Io,
    InvalidVolume,
    Unsupported,
    InvalidPath,
    NotFound,
    AlreadyExists,
    NotDirectory,
    NotFile,
    NoSpace,
    NoMemory,
    ReadOnly,
    Busy,
    TooLarge,
}

pub type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
    ReadOnly,
    ReadWrite,
}

// Reserve a registered device before reading its metadata. The guard holds
// the registry lock only while adding/removing an entry, never during I/O.
static DEVICES: Mutex<Vec<Arc<dyn BlockDevice>>> = Mutex::new(Vec::new());

struct Device(Arc<dyn BlockDevice>);

impl Device {
    fn acquire(device: Arc<dyn BlockDevice>) -> Result<Self> {
        let mut devices = DEVICES.lock();
        if devices.iter().any(|d| d.id() == device.id()) {
            return Err(Error::Busy);
        }
        devices.push(device.clone());
        Ok(Self(device))
    }

    fn read(&self, index: usize) -> Result<Vec<u8>> {
        let mut buf = vec![0; BLOCK];
        self.0
            .read_bytes(index * BLOCK, &mut buf)
            .map_err(|_| Error::Io)?;
        Ok(buf)
    }

    fn write(&self, index: usize, buf: &[u8]) -> Result<()> {
        self.0
            .write_bytes(index * BLOCK, buf)
            .map_err(|_| Error::Io)
    }

    fn flush(&self) -> Result<()> {
        match self.0.sync() {
            Ok(BioStatus::Complete) => Ok(()),
            _ => Err(Error::Io),
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        DEVICES.lock().retain(|d| !Arc::ptr_eq(d, &self.0));
    }
}

/// An exclusive mount on a whole disk or non-overlapping partition.
pub struct Ext2 {
    device: Device,
    layout: Layout,
    access: Access,
    poisoned: bool,
}

impl Ext2 {
    pub fn mount(device: Arc<dyn BlockDevice>, access: Access) -> Result<Self> {
        let device = Device::acquire(device)?;
        let superblock = device.read(0)?;
        let layout = Layout::parse(
            &superblock,
            &device.read(layout::GROUP_DESC_BLOCK)?,
            device.0.metadata().nr_sectors,
        )?;
        if access == Access::ReadWrite {
            layout.verify_allocations(&device)?;
        }
        let mut volume = Self {
            device,
            layout,
            access,
            poisoned: false,
        };
        let edit = Edit::new(&mut volume)?;
        if edit.inode(ROOT)?.kind() != DIRECTORY {
            return Err(Error::InvalidVolume);
        }
        Ok(volume)
    }

    pub fn open(&mut self, path: &str) -> Result<File<'_>> {
        let ino = self.lookup_regular_file(path)?;
        Ok(File { volume: self, ino })
    }

    fn lookup_regular_file(&mut self, path: &str) -> Result<usize> {
        let (parent, name) = split_path(path)?;
        let edit = Edit::new(self)?;
        let dir = edit.directory(parent)?;
        let ino = edit.lookup(&dir, name)?.ok_or(Error::NotFound)?;
        if edit.inode(ino)?.kind() != REGULAR {
            return Err(Error::NotFile);
        }
        Ok(ino)
    }

    /// Exclusively creates a regular file. Time is supplied in Unix seconds.
    pub fn create(&mut self, path: &str, unix_time_secs: u32) -> Result<File<'_>> {
        let ino = self.create_regular_file(path, unix_time_secs)?;
        Ok(File { volume: self, ino })
    }

    fn create_regular_file(&mut self, path: &str, unix_time_secs: u32) -> Result<usize> {
        let (parent, name) = split_path(path)?;
        self.writable()?;
        let mut edit = Edit::new(self)?;
        let (dir_ino, mut dir) = edit.directory_with_id(parent)?;
        if edit.lookup(&dir, name)?.is_some() {
            return Err(Error::AlreadyExists);
        }
        let ino = edit.allocate_inode()?;
        let inode = layout::Inode::regular(edit.fs.layout.inode_size, unix_time_secs);
        edit.save_inode(ino, &inode)?;
        edit.insert(&mut dir, name, ino)?;
        dir.touch(unix_time_secs);
        edit.save_inode(dir_ino, &dir)?;
        edit.commit(unix_time_secs)?;
        Ok(ino)
    }

    /// Removes a regular file with one link and flushes the change to disk.
    ///
    /// Open files exclusively borrow this volume. Files with multiple hard
    /// links are currently unsupported for removal.
    pub fn remove_file(&mut self, path: &str, unix_time_secs: u32) -> Result<()> {
        self.remove_regular_file(path, unix_time_secs, |_| false)
    }

    fn remove_regular_file(
        &mut self,
        path: &str,
        unix_time_secs: u32,
        is_open: impl FnOnce(usize) -> bool,
    ) -> Result<()> {
        let (parent, name) = split_path(path)?;
        self.writable()?;
        let mut edit = Edit::new(self)?;
        let (dir_ino, mut dir) = edit.directory_with_id(parent)?;
        let ino = edit.remove_entry(&dir, name)?;
        if is_open(ino) {
            return Err(Error::Busy);
        }
        edit.free_file(ino)?;
        dir.touch(unix_time_secs);
        edit.save_inode(dir_ino, &dir)?;
        edit.commit(unix_time_secs)
    }

    fn rename_regular_file(
        &mut self,
        source: &str,
        destination: &str,
        unix_time_secs: u32,
        is_open: impl FnOnce(usize) -> bool,
    ) -> Result<()> {
        let (src_parent, src_name) = split_path(source)?;
        let (dst_parent, dst_name) = split_path(destination)?;
        self.writable()?;
        let mut edit = Edit::new(self)?;
        let (dir_ino, mut dir) = edit.directory_with_id(src_parent)?;
        let (destination_dir, _) = edit.directory_with_id(dst_parent)?;
        if dir_ino != destination_dir {
            return Err(Error::Unsupported);
        }
        let incoming = edit.lookup(&dir, src_name)?.ok_or(Error::NotFound)?;
        if edit.load_inode(incoming)?.kind() != REGULAR {
            return Err(Error::NotFile);
        }
        let displaced = edit.lookup(&dir, dst_name)?;
        if displaced == Some(incoming) {
            return Ok(());
        }
        if let Some(displaced) = displaced {
            if is_open(displaced) {
                return Err(Error::Busy);
            }
            edit.free_file(displaced)?;
            edit.replace_regular_file_entry(&dir, dst_name, incoming)?;
        } else {
            edit.insert(&mut dir, dst_name, incoming)?;
        }
        edit.remove_entry(&dir, src_name)?;
        dir.touch(unix_time_secs);
        edit.save_inode(dir_ino, &dir)?;
        if displaced.is_some() {
            edit.commit_replacement(unix_time_secs)
        } else {
            edit.commit(unix_time_secs)
        }
    }

    fn writable(&self) -> Result<()> {
        if self.poisoned {
            return Err(Error::Io);
        }
        if self.access == Access::ReadOnly {
            return Err(Error::ReadOnly);
        }
        Ok(())
    }

    pub fn sync(&self) -> Result<()> {
        if self.poisoned {
            return Err(Error::Io);
        }
        self.device.flush()
    }
}

/// An open file borrows its volume, serializing operations on this mount.
pub struct File<'a> {
    volume: &'a mut Ext2,
    ino: usize,
}

impl File<'_> {
    /// Returns the current length in bytes.
    pub fn size(&mut self) -> Result<usize> {
        Ok(Edit::new(self.volume)?.inode(self.ino)?.size())
    }

    /// Changes the file length. Newly visible bytes read as zero.
    pub fn set_len(&mut self, size: usize, unix_time_secs: u32) -> Result<()> {
        self.volume.writable()?;
        if size > MAX_FILE_SIZE {
            return Err(Error::TooLarge);
        }
        let mut edit = Edit::new(self.volume)?;
        let mut inode = edit.load_inode(self.ino)?;
        let old_size = inode.size();
        if size == old_size {
            return Ok(());
        }
        let boundary = size.min(old_size);
        let tail = boundary % BLOCK;
        let range = (size > old_size).then(|| boundary / BLOCK..boundary.div_ceil(BLOCK));
        let mut map = edit.block_map(&inode, range)?;
        if tail != 0 {
            let ptr = map.data_pointer(&inode, boundary / BLOCK);
            if ptr != 0 {
                edit.block_mut(ptr, WriteOrder::Data)?[tail..].fill(0);
            }
        }
        if size < old_size {
            edit.discard_file_blocks(&mut inode, &mut map, size.div_ceil(BLOCK))?;
        }
        inode.set_size(size);
        inode.touch(unix_time_secs);
        edit.save_inode(self.ino, &inode)?;
        edit.commit(unix_time_secs)
    }

    pub fn read_at(&mut self, offset: usize, buf: &mut [u8]) -> Result<usize> {
        let edit = Edit::new(self.volume)?;
        let inode = edit.load_inode(self.ino)?;
        let count = buf.len().min(inode.size().saturating_sub(offset));
        let range = if count == 0 {
            0..0
        } else {
            offset / BLOCK..(offset + count).div_ceil(BLOCK)
        };
        let map = edit.block_map(&inode, Some(range))?;
        let mut copied = 0;
        while copied < count {
            let pos = offset + copied;
            let start = pos % BLOCK;
            let n = (count - copied).min(BLOCK - start);
            let ptr = map.data_pointer(&inode, pos / BLOCK);
            let out = &mut buf[copied..copied + n];
            if ptr == 0 {
                out.fill(0);
            } else {
                out.copy_from_slice(&edit.read(ptr)?[start..start + n]);
            }
            copied += n;
        }
        Ok(count)
    }

    /// Writes the entire buffer or returns an error. Holes read as zero.
    pub fn write_at(&mut self, offset: usize, buf: &[u8], unix_time_secs: u32) -> Result<()> {
        self.volume.writable()?;
        if buf.is_empty() {
            return Ok(());
        }
        let end = offset
            .checked_add(buf.len())
            .filter(|&n| n <= MAX_FILE_SIZE)
            .ok_or(Error::TooLarge)?;
        let mut edit = Edit::new(self.volume)?;
        let mut inode = edit.load_inode(self.ino)?;
        let old_size = inode.size();
        let clear_old_tail = offset > old_size && !old_size.is_multiple_of(BLOCK);
        let map_start = if clear_old_tail { old_size } else { offset };
        let mut map = edit.block_map(&inode, Some(map_start / BLOCK..end.div_ceil(BLOCK)))?;
        if clear_old_tail {
            let ptr = map.data_pointer(&inode, old_size / BLOCK);
            if ptr != 0 {
                let start = old_size % BLOCK;
                let n = (offset - old_size).min(BLOCK - start);
                edit.block_mut(ptr, WriteOrder::Data)?[start..start + n].fill(0);
            }
        }
        let mut pos = offset;
        while pos < end {
            let index = pos / BLOCK;
            let mut ptr = map.data_pointer(&inode, index);
            if ptr == 0 {
                ptr = edit.allocate_file_block(&mut inode, &mut map, index)?;
            }
            let start = pos % BLOCK;
            let n = (end - pos).min(BLOCK - start);
            edit.block_mut(ptr, WriteOrder::Data)?[start..start + n]
                .copy_from_slice(&buf[pos - offset..pos - offset + n]);
            pos += n;
        }
        inode.set_size(old_size.max(end));
        inode.touch(unix_time_secs);
        edit.save_inode(self.ino, &inode)?;
        edit.commit(unix_time_secs)
    }
}

fn split_path(path: &str) -> Result<(&str, &[u8])> {
    let path = path.strip_prefix('/').ok_or(Error::InvalidPath)?;
    if path.split('/').any(|part| {
        part.is_empty()
            || part.len() > 255
            || matches!(part, "." | "..")
            || part.as_bytes().contains(&0)
    }) {
        return Err(Error::InvalidPath);
    }
    let (parent, file) = path.rsplit_once('/').unwrap_or(("", path));
    Ok((parent, file.as_bytes()))
}
