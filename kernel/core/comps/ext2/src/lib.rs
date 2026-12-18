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
//! A buffered overwrite stages whole blocks until explicitly synchronized.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod edit;
mod layout;
mod shared;

use alloc::{sync::Arc, vec, vec::Vec};
use core::ops::Range;

use aster_block::{
    BlockDevice,
    bio::{BioDirection, BioSegment, BioStatus},
    id::Bid,
};
use io_util::batch::IoBatch;
use ostd::{
    mm::{VmIo, VmReader},
    sync::Mutex,
};
pub use shared::{FileMetadata, SharedExt2, SharedFile};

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

/// Controls when a writable mount marks its primary superblock clean.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CleanPolicy {
    /// Mark the volume clean after each durable edit.
    PerCommit,
    /// Keep the volume unclean until explicitly unmounted.
    UntilUnmount,
}

/// Policies selected for the lifetime of one mount.
#[derive(Clone, Copy, Debug)]
pub struct MountOptions {
    pub clean_policy: CleanPolicy,
    cache_directory_block: bool,
    merge_allocation_writes: bool,
}

#[cfg(feature = "io-diagnostics")]
impl MountOptions {
    /// Overrides the directory cache for an I/O comparison.
    pub fn set_directory_cache(&mut self, enabled: bool) {
        self.cache_directory_block = enabled;
    }

    /// Overrides allocation write merging for an I/O comparison.
    pub fn set_allocation_write_merging(&mut self, enabled: bool) {
        self.merge_allocation_writes = enabled;
    }
}

impl Default for MountOptions {
    fn default() -> Self {
        Self {
            clean_policy: CleanPolicy::PerCommit,
            cache_directory_block: true,
            merge_allocation_writes: true,
        }
    }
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

    fn submit_blocks(&self, first: usize, blocks: &[&[u8]], batch: &mut IoBatch) -> Result<()> {
        const { assert!(BLOCK == aster_block::BLOCK_SIZE) };
        debug_assert!(!blocks.is_empty());
        let mut segments = Vec::with_capacity(blocks.len());
        for block in blocks {
            debug_assert_eq!(block.len(), BLOCK);
            // Allocate each DMA segment independently so a run does not
            // require a physically contiguous allocation in memory.
            let segment =
                BioSegment::try_alloc(1, BioDirection::ToDevice).map_err(|_| Error::NoMemory)?;
            segment
                .write(0, &mut VmReader::from(*block).to_fallible())
                .map_err(|_| Error::Io)?;
            segments.push(segment);
        }
        self.0
            .write_blocks_async(Bid::from_offset(first * BLOCK), segments, None, batch)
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
    options: MountOptions,
    last_write_time: Option<u32>,
    poisoned: bool,
    metadata: Mutex<MetadataCache>,
    // A separate slot keeps directory scans from evicting fixed metadata.
    directory_block: Mutex<Option<(usize, Vec<u8>)>>,
}

// Only fixed metadata blocks may enter this mount-local, direct-mapped cache.
// File data, directories and indirect blocks can change roles after allocation.
#[derive(Default)]
struct MetadataCache([Option<(usize, Vec<u8>)>; 16]);

impl MetadataCache {
    fn get(&self, index: usize) -> Option<Vec<u8>> {
        self.0[index % self.0.len()]
            .as_ref()
            .filter(|(block, _)| *block == index)
            .map(|(_, data)| data.clone())
    }

    fn insert(&mut self, index: usize, data: Vec<u8>) {
        self.0[index % self.0.len()] = Some((index, data));
    }
}

impl Ext2 {
    pub fn mount(device: Arc<dyn BlockDevice>, access: Access) -> Result<Self> {
        Self::mount_with_options(device, access, MountOptions::default())
    }

    /// Mounts a clean volume. With `UntilUnmount`, dropping the mount or
    /// shutting down without calling `unmount` leaves the volume unclean.
    pub fn mount_with_policy(
        device: Arc<dyn BlockDevice>,
        access: Access,
        clean_policy: CleanPolicy,
    ) -> Result<Self> {
        Self::mount_with_options(
            device,
            access,
            MountOptions {
                clean_policy,
                ..MountOptions::default()
            },
        )
    }

    pub fn mount_with_options(
        device: Arc<dyn BlockDevice>,
        access: Access,
        options: MountOptions,
    ) -> Result<Self> {
        if access == Access::ReadOnly && options.clean_policy == CleanPolicy::UntilUnmount {
            return Err(Error::ReadOnly);
        }
        let device = Device::acquire(device)?;
        let superblock = device.read(0)?;
        let group_descriptors = device.read(layout::GROUP_DESC_BLOCK)?;
        let layout = Layout::parse(
            &superblock,
            &group_descriptors,
            device.0.metadata().nr_sectors,
        )?;
        let mut metadata = MetadataCache::default();
        if access == Access::ReadWrite {
            let bitmaps = layout.verify_allocations(&device)?;
            // Prefer the groups near the root inode when cache slots collide.
            for (group, bitmap) in layout.groups.iter().zip(bitmaps).rev() {
                metadata.insert(group.block_bitmap, bitmap);
            }
        }
        metadata.insert(0, superblock);
        metadata.insert(layout::GROUP_DESC_BLOCK, group_descriptors);
        let mut volume = Self {
            device,
            layout,
            access,
            options,
            last_write_time: None,
            poisoned: false,
            metadata: Mutex::new(metadata),
            directory_block: Mutex::new(None),
        };
        let edit = Edit::new(&mut volume)?;
        if edit.inode(ROOT)?.kind() != DIRECTORY {
            return Err(Error::InvalidVolume);
        }
        if options.clean_policy == CleanPolicy::UntilUnmount {
            let mut sb = volume.read_block(0)?;
            layout::put16(&mut sb, layout::STATE, 0);
            volume.device.write(0, &sb)?;
            volume.device.flush()?;
            volume.metadata.get_mut().insert(0, sb);
        }
        Ok(volume)
    }

    /// Releases the mount and, if needed, marks it clean on disk.
    ///
    /// A mount fenced by a failed edit cannot be marked clean. An I/O error
    /// during unmount leaves the final on-disk clean flag uncertain.
    pub fn unmount(self) -> Result<()> {
        self.finish_unmount()
    }

    fn finish_unmount(&self) -> Result<()> {
        if self.poisoned {
            return Err(Error::Io);
        }
        if self.options.clean_policy == CleanPolicy::UntilUnmount {
            // Every successful edit has already flushed its data and metadata.
            let mut sb = self.read_block(0)?;
            if let Some(time) = self.last_write_time {
                layout::put32(&mut sb, layout::LAST_WRITE_TIME, time);
            }
            layout::put16(&mut sb, layout::STATE, 1);
            self.device.write(0, &sb)?;
            self.device.flush()?;
        }
        Ok(())
    }

    fn read_block(&self, index: usize) -> Result<Vec<u8>> {
        if self.layout.data_block(index) {
            return self.device.read(index);
        }
        if let Some(data) = self.metadata.lock().get(index) {
            return Ok(data);
        }
        let data = self.device.read(index)?;
        self.metadata.lock().insert(index, data.clone());
        Ok(data)
    }

    fn read_directory_block(&self, index: usize) -> Result<Vec<u8>> {
        if !self.layout.data_block(index) {
            return Err(Error::InvalidVolume);
        }
        if !self.options.cache_directory_block {
            return self.device.read(index);
        }
        if let Some((block, data)) = &*self.directory_block.lock()
            && *block == index
        {
            return Ok(data.clone());
        }
        let data = self.device.read(index)?;
        *self.directory_block.lock() = Some((index, data.clone()));
        Ok(data)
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
        let ino = self.create_regular_file(path, 0o600, unix_time_secs)?;
        Ok(File { volume: self, ino })
    }

    fn create_regular_file(
        &mut self,
        path: &str,
        permissions: u16,
        unix_time_secs: u32,
    ) -> Result<usize> {
        let (edit, ino) = self.edit_create_regular_file(path, permissions, unix_time_secs)?;
        edit.commit(unix_time_secs)?;
        Ok(ino)
    }

    fn edit_create_regular_file(
        &mut self,
        path: &str,
        permissions: u16,
        unix_time_secs: u32,
    ) -> Result<(Edit<'_>, usize)> {
        let (parent, name) = split_path(path)?;
        self.writable()?;
        let mut edit = Edit::new(self)?;
        let (dir_ino, mut dir) = edit.directory_with_id(parent)?;
        if edit.lookup(&dir, name)?.is_some() {
            return Err(Error::AlreadyExists);
        }
        let ino = edit.allocate_inode()?;
        let inode = layout::Inode::regular(edit.fs.layout.inode_size, permissions, unix_time_secs);
        edit.save_inode(ino, &inode)?;
        edit.insert(&mut dir, name, ino)?;
        dir.touch(unix_time_secs);
        edit.save_inode(dir_ino, &dir)?;
        Ok((edit, ino))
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
        let (destination_dir, mut dest) = edit.directory_with_id(dst_parent)?;
        let incoming = edit.lookup(&dir, src_name)?.ok_or(Error::NotFound)?;
        if edit.load_inode(incoming)?.kind() != REGULAR {
            return Err(Error::NotFile);
        }
        if dir_ino != destination_dir {
            let displaced = edit.lookup(&dest, dst_name)?;
            if displaced == Some(incoming) { return Ok(()); }
            if let Some(old) = displaced {
                if is_open(old) { return Err(Error::Busy); }
                edit.free_file(old)?;
                edit.replace_regular_file_entry(&dest, dst_name, incoming)?;
            } else {
                edit.insert(&mut dest, dst_name, incoming)?;
            }
            edit.remove_entry(&dir, src_name)?;
            dest.touch(unix_time_secs);
            dir.touch(unix_time_secs);
            edit.save_inode(destination_dir, &dest)?;
            edit.save_inode(dir_ino, &dir)?;
            // Reclaim an old target only after both directory writes.
            return if displaced.is_some() {
                edit.commit_replacement(unix_time_secs)
            } else {
                edit.commit(unix_time_secs)
            };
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

/// An exclusive batch of whole-block overwrites to a preallocated file range.
///
/// Dropping the batch discards staged writes. Call `sync` to persist them.
#[must_use]
pub struct BufferedOverwrite<'a> {
    edit: Edit<'a>,
    ino: usize,
    inode: layout::Inode,
    range: Range<usize>,
    blocks: Vec<usize>,
    written: bool,
}

impl BufferedOverwrite<'_> {
    /// Stages aligned whole blocks at an absolute file offset inside the range.
    pub fn write_at(&mut self, offset: usize, buf: &[u8]) -> Result<()> {
        if !offset.is_multiple_of(BLOCK)
            || !buf.len().is_multiple_of(BLOCK)
            || offset < self.range.start
            || offset
                .checked_add(buf.len())
                .is_none_or(|end| end > self.range.end)
        {
            return Err(Error::Unsupported);
        }
        let first = (offset - self.range.start) / BLOCK;
        for (index, data) in buf.as_chunks::<BLOCK>().0.iter().enumerate() {
            self.edit
                .overwrite_data_block(self.blocks[first + index], data)?;
        }
        self.written |= !buf.is_empty();
        Ok(())
    }

    /// Commits all staged writes in one ordered device update.
    pub fn sync(mut self, unix_time_secs: u32) -> Result<()> {
        if !self.written {
            return Ok(());
        }
        self.inode.touch(unix_time_secs);
        self.edit.save_inode(self.ino, &self.inode)?;
        self.edit.commit(unix_time_secs)
    }
}

impl File<'_> {
    /// Starts a buffered overwrite of an aligned, allocated range up to 64 KiB.
    /// The batch borrows this file until it is synchronized or discarded.
    pub fn begin_overwrite(&mut self, range: Range<usize>) -> Result<BufferedOverwrite<'_>> {
        const MAX_BUFFERED_BYTES: usize = 64 * 1024;
        self.volume.writable()?;
        if range.is_empty()
            || !range.start.is_multiple_of(BLOCK)
            || !range.end.is_multiple_of(BLOCK)
            || range.end - range.start > MAX_BUFFERED_BYTES
        {
            return Err(Error::Unsupported);
        }
        let mut edit = Edit::new(self.volume)?;
        let inode = edit.load_inode_for_update(self.ino)?;
        if range.end > inode.size() {
            return Err(Error::Unsupported);
        }
        let indices = range.start / BLOCK..range.end / BLOCK;
        let map = edit.block_map(&inode, Some(indices.clone()))?;
        let blocks: Vec<_> = indices
            .map(|index| map.data_pointer(&inode, index))
            .collect();
        if blocks.contains(&0) {
            return Err(Error::Unsupported);
        }
        Ok(BufferedOverwrite {
            edit,
            ino: self.ino,
            inode,
            range,
            blocks,
            written: false,
        })
    }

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
        let mut edit = Edit::new(self.volume)?;
        edit_file_write(&mut edit, self.ino, offset, buf, unix_time_secs)?;
        edit.commit(unix_time_secs)
    }
}

fn edit_file_write(
    edit: &mut Edit<'_>,
    ino: usize,
    offset: usize,
    buf: &[u8],
    unix_time_secs: u32,
) -> Result<()> {
    let end = offset
        .checked_add(buf.len())
        .filter(|&n| n <= MAX_FILE_SIZE)
        .ok_or(Error::TooLarge)?;
    let mut inode = edit.load_inode(ino)?;
    let original_inode = inode.bytes().to_vec();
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
        let data = &buf[pos - offset..pos - offset + n];
        if n == BLOCK {
            edit.overwrite_data_block(ptr, data)?;
        } else {
            edit.block_mut(ptr, WriteOrder::Data)?[start..start + n].copy_from_slice(data);
        }
        pos += n;
    }
    inode.set_size(old_size.max(end));
    inode.touch(unix_time_secs);
    if inode.bytes() != original_inode.as_slice() {
        edit.save_inode(ino, &inode)?;
    }
    Ok(())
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
