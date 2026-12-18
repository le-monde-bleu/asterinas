// SPDX-License-Identifier: MPL-2.0

//! The disk layout follows the superblock, group descriptor, inode and directory
//! records in Asterinas' fs/fs_impls/ext2. All fields below are little-endian.

use alloc::{
    collections::{BTreeMap, BTreeSet},
    vec,
    vec::Vec,
};
use core::ops::Range;

use super::{Device, Error, Result};

pub(super) const BLOCK: usize = 4096;
pub(super) const SECTORS_PER_BLOCK: usize = BLOCK / aster_block::SECTOR_SIZE;
pub(super) const SUPER: usize = 1024;
pub(super) const LAST_WRITE_TIME: usize = SUPER + 48;
pub(super) const STATE: usize = SUPER + 58;
pub(super) const DIRECT: usize = 12;
pub(super) const SINGLE_INDIRECT: usize = DIRECT;
pub(super) const DOUBLE_INDIRECT: usize = DIRECT + 1;
const POINTER_SIZE: usize = size_of::<u32>();
const INDIRECT_ENTRIES: usize = BLOCK / POINTER_SIZE;
// Keep sparse files within the size range that needs no LARGE_FILE flag update.
pub(super) const MAX_FILE_SIZE: usize = i32::MAX as usize;
pub(super) const REGULAR: u16 = 0x8000;
pub(super) const DIRECTORY: u16 = 0x4000;
pub(super) const ROOT: usize = 2;

pub(super) fn word(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

pub(super) fn dword(b: &[u8], at: usize) -> usize {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize
}

pub(super) fn put16(b: &mut [u8], at: usize, value: u16) {
    b[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

pub(super) fn put32(b: &mut [u8], at: usize, value: u32) {
    b[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

pub(super) fn marked(bitmap: &[u8], bit: usize) -> bool {
    bitmap[bit / 8] & (1 << (bit % 8)) != 0
}

pub(super) fn first_clear_bit(bitmap: &[u8], range: Range<usize>) -> Option<usize> {
    if range.is_empty() {
        return None;
    }
    let start_byte = range.start / 8;
    for (index, &byte) in bitmap[start_byte..range.end.div_ceil(8)].iter().enumerate() {
        let base = (start_byte + index) * 8;
        let available = !byte & (u8::MAX << range.start.saturating_sub(base));
        if available != 0 {
            let bit = base + available.trailing_zeros() as usize;
            return (bit < range.end).then_some(bit);
        }
    }
    None
}

fn verification_buffer<T: Clone>(len: usize, value: T) -> Result<Vec<T>> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(len).map_err(|_| Error::NoMemory)?;
    buffer.resize(len, value);
    Ok(buffer)
}

pub(super) struct Layout {
    pub(super) blocks: usize,
    pub(super) inodes: usize,
    pub(super) first_ino: usize,
    pub(super) inode_size: usize,
    pub(super) blocks_per_group: usize,
    pub(super) inodes_per_group: usize,
    pub(super) groups: Vec<Group>,
}

#[derive(Clone, Copy)]
pub(super) struct Group {
    pub(super) descriptor: usize,
    pub(super) start: usize,
    pub(super) end: usize,
    metadata_end: usize,
    pub(super) block_bitmap: usize,
    pub(super) inode_bitmap: usize,
    inode_table: usize,
    table_end: usize,
    free_blocks: usize,
    free_inodes: usize,
}

const REVISION: usize = 76;
const LOG_BLOCK_SIZE: usize = 24;
const LOG_FRAGMENT_SIZE: usize = 28;
const FIRST_DATA_BLOCK: usize = 20;
const CREATOR_OS: usize = 72;
const COMPAT: usize = 92;
const INCOMPAT: usize = 96;
const RO_COMPAT: usize = 100;
const LAST_ORPHAN: usize = 232;
const FILETYPE: usize = 2;
const SPARSE_SUPER_AND_LARGE_FILE: usize = 3;
const SPARSE_SUPER: usize = 1;
const GROUP_DESC_SIZE: usize = 32;
pub(super) const GROUP_DESC_BLOCK: usize = 1;

impl Layout {
    pub(super) fn parse(block0: &[u8], group: &[u8], sectors: usize) -> Result<Self> {
        let sb = &block0[SUPER..];
        if word(sb, 56) != 0xef53 {
            return Err(Error::InvalidVolume);
        }
        // Dynamic revision and FILETYPE entries. The read/write profile
        // supports one primary block of group descriptors.
        if dword(sb, REVISION) != 1
            || dword(sb, LOG_BLOCK_SIZE) != 2
            || dword(sb, LOG_FRAGMENT_SIZE) != 2
            || dword(sb, FIRST_DATA_BLOCK) != 0
            || dword(sb, CREATOR_OS) != 0
            || dword(sb, COMPAT) != 0
            || dword(sb, INCOMPAT) != FILETYPE
            || dword(sb, RO_COMPAT) & !SPARSE_SUPER_AND_LARGE_FILE != 0
        {
            return Err(Error::Unsupported);
        }
        if word(sb, 58) != 1 || dword(sb, LAST_ORPHAN) != 0 {
            return Err(Error::InvalidVolume);
        }
        let blocks = dword(sb, 4);
        let blocks_per_group = dword(sb, 32);
        let inodes = dword(sb, 0);
        let inodes_per_group = dword(sb, 40);
        let inode_size = usize::from(word(sb, 88));
        if blocks < 4
            || !(4..=BLOCK * 8).contains(&blocks_per_group)
            || dword(sb, 36) != blocks_per_group
            || blocks > sectors / SECTORS_PER_BLOCK
            || !(11..=BLOCK * 8).contains(&inodes_per_group)
            || !(128..=BLOCK).contains(&inode_size)
            || !inode_size.is_power_of_two()
            || dword(sb, 84) != 11
        {
            return Err(Error::Unsupported);
        }
        let group_count = blocks.div_ceil(blocks_per_group);
        if group_count > BLOCK / GROUP_DESC_SIZE || inodes != group_count * inodes_per_group {
            return Err(Error::Unsupported);
        }
        let sparse_super = dword(sb, RO_COMPAT) & SPARSE_SUPER != 0;
        let table_blocks = (inodes_per_group * inode_size).div_ceil(BLOCK);
        let mut groups = Vec::new();
        for index in 0..group_count {
            let descriptor = index * GROUP_DESC_SIZE;
            let desc = &group[descriptor..descriptor + GROUP_DESC_SIZE];
            let start = index * blocks_per_group;
            let end = (start + blocks_per_group).min(blocks);
            let metadata_end = start
                + if has_superblock(index, sparse_super) {
                    2
                } else {
                    0
                };
            let block_bitmap = dword(desc, 0);
            let inode_bitmap = dword(desc, 4);
            let inode_table = dword(desc, 8);
            let table_end = inode_table
                .checked_add(table_blocks)
                .ok_or(Error::InvalidVolume)?;
            let table = inode_table..table_end;
            let free_blocks = usize::from(word(desc, 12));
            let free_inodes = usize::from(word(desc, 14));
            if inode_table < metadata_end
                || table_end > end
                || block_bitmap == inode_bitmap
                || [block_bitmap, inode_bitmap]
                    .iter()
                    .any(|&block| !(metadata_end..end).contains(&block) || table.contains(&block))
                || free_blocks > end - start
                || free_inodes > inodes_per_group
            {
                return Err(Error::InvalidVolume);
            }
            groups.push(Group {
                descriptor,
                start,
                end,
                metadata_end,
                block_bitmap,
                inode_bitmap,
                inode_table,
                table_end,
                free_blocks,
                free_inodes,
            });
        }
        if groups.iter().map(|group| group.free_blocks).sum::<usize>() != dword(sb, 12)
            || groups.iter().map(|group| group.free_inodes).sum::<usize>() != dword(sb, 16)
        {
            return Err(Error::InvalidVolume);
        }
        Ok(Self {
            blocks,
            inodes,
            first_ino: 11,
            inode_size,
            blocks_per_group,
            inodes_per_group,
            groups,
        })
    }

    /// Verify the allocation maps once, before exposing a writable volume.
    /// Read each occupied inode-table block once. Each inode number is visited
    /// once, including files with several hard links. Return the verified
    /// block bitmaps in group order for reuse by the mount.
    pub(super) fn verify_allocations(&self, device: &Device) -> Result<Vec<Vec<u8>>> {
        let mut block_bitmaps = Vec::new();
        let mut inode_bitmaps = Vec::new();
        for group in &self.groups {
            block_bitmaps.push(device.read(group.block_bitmap)?);
            inode_bitmaps.push(device.read(group.inode_bitmap)?);
        }
        let inode_used_fn = |ino: usize| {
            let (group, bit) = self.inode_position(ino).ok_or(Error::InvalidVolume)?;
            Ok(marked(&inode_bitmaps[group], bit))
        };
        let block_used_fn = |block: usize| {
            let (group, bit) = self.block_position(block).ok_or(Error::InvalidVolume)?;
            Ok(marked(&block_bitmaps[group], bit))
        };
        let mut claimed = verification_buffer(self.blocks.div_ceil(8), 0u8)?;
        let mut regular_links = verification_buffer(self.inodes, None)?;
        let mut references = verification_buffer(self.inodes, 0u32)?;
        let mut cached = None;
        let mut table = Vec::new();
        for ino in 1..=self.inodes {
            if !inode_used_fn(ino)? {
                if ino < self.first_ino {
                    return Err(Error::InvalidVolume);
                }
                continue;
            }
            let (block, pos) = self.inode_slot(ino)?;
            if cached != Some(block) {
                table = device.read(block)?;
                cached = Some(block);
            }
            let inode = Inode::decode(&table[pos..pos + self.inode_size]);
            if ino < self.first_ino && ino != ROOT {
                // Reserved inodes with data (e.g. a bad-block list) need
                // ownership rules outside this mount profile.
                if inode.kind() != 0
                    || inode.sectors() != 0
                    || (0..15).any(|i| inode.pointer(i) != 0)
                {
                    return Err(Error::Unsupported);
                }
                continue;
            }
            let map = inode.block_map(self, block_used_fn, device, None)?;
            if inode.kind() == REGULAR {
                regular_links[ino - 1] = Some(inode.links());
            }
            for ptr in map.allocated_blocks(&inode) {
                if marked(&claimed, ptr) {
                    return Err(Error::InvalidVolume);
                }
                claimed[ptr / 8] |= 1 << (ptr % 8);
                if inode.kind() == DIRECTORY {
                    let block = device.read(ptr)?;
                    let mut pos = 0;
                    while pos < BLOCK {
                        let entry = Entry::parse(&block, pos)?;
                        if entry.ino != 0 {
                            if !inode_used_fn(entry.ino)? {
                                return Err(Error::InvalidVolume);
                            }
                            references[entry.ino - 1] += 1;
                        }
                        pos += entry.len;
                    }
                }
            }
        }
        // Removal may free an inode only when no other name can reference it.
        if regular_links
            .into_iter()
            .zip(references)
            .any(|(links, references)| {
                links.is_some_and(|links| links == 0 || u32::from(links) != references)
            })
        {
            return Err(Error::InvalidVolume);
        }
        for (index, group) in self.groups.iter().enumerate() {
            let mut free_blocks = 0;
            for block in group.start..group.end {
                let expected = !group.data_block(block) || marked(&claimed, block);
                if marked(&block_bitmaps[index], block - group.start) != expected {
                    return Err(Error::InvalidVolume);
                }
                free_blocks += usize::from(!expected);
            }
            let free_inodes = (0..self.inodes_per_group)
                .filter(|&bit| !marked(&inode_bitmaps[index], bit))
                .count();
            if free_blocks != group.free_blocks || free_inodes != group.free_inodes {
                return Err(Error::InvalidVolume);
            }
        }
        Ok(block_bitmaps)
    }

    pub(super) fn data_block(&self, block: usize) -> bool {
        self.block_position(block)
            .is_some_and(|(group, _)| self.groups[group].data_block(block))
    }

    pub(super) fn block_position(&self, block: usize) -> Option<(usize, usize)> {
        (block < self.blocks)
            .then(|| (block / self.blocks_per_group, block % self.blocks_per_group))
    }

    pub(super) fn inode_position(&self, ino: usize) -> Option<(usize, usize)> {
        (1..=self.inodes).contains(&ino).then(|| {
            let index = ino - 1;
            (index / self.inodes_per_group, index % self.inodes_per_group)
        })
    }

    pub(super) fn inode_slot(&self, ino: usize) -> Result<(usize, usize)> {
        let (group, bit) = self.inode_position(ino).ok_or(Error::InvalidVolume)?;
        let pos = bit * self.inode_size;
        Ok((self.groups[group].inode_table + pos / BLOCK, pos % BLOCK))
    }
}

impl Group {
    pub(super) fn data_block(&self, block: usize) -> bool {
        (self.metadata_end..self.end).contains(&block)
            && block != self.block_bitmap
            && block != self.inode_bitmap
            && !(self.inode_table..self.table_end).contains(&block)
    }
}

fn has_superblock(group: usize, sparse: bool) -> bool {
    !sparse
        || group <= 1
        || [3, 5, 7].into_iter().any(|base| {
            let mut index = group;
            while index.is_multiple_of(base) {
                index /= base;
            }
            index == 1
        })
}

pub(super) struct Inode(Vec<u8>);

/// Loaded leaf indexes, keyed by logical range.
/// Leaf zero is singly indirect.
pub(super) struct BlockMap {
    pub(super) leaves: BTreeMap<usize, IndexBlock>,
}

pub(super) struct IndexBlock {
    pub(super) block: usize,
    pub(super) bytes: Vec<u8>,
}

impl BlockMap {
    pub(super) fn data_pointer(&self, inode: &Inode, index: usize) -> usize {
        if index < DIRECT {
            inode.pointer(index)
        } else {
            let (leaf, byte_offset) = Self::locate(index);
            self.leaves
                .get(&leaf)
                .map_or(0, |index| dword(&index.bytes, byte_offset))
        }
    }

    /// Returns the logical leaf number and the byte offset within it.
    pub(super) fn locate(index: usize) -> (usize, usize) {
        let indexed = index - DIRECT;
        (
            indexed / INDIRECT_ENTRIES,
            indexed % INDIRECT_ENTRIES * POINTER_SIZE,
        )
    }

    pub(super) fn child_offset(leaf: usize) -> usize {
        (leaf - 1) * POINTER_SIZE
    }

    pub(super) fn data_entries(&self, inode: &Inode) -> impl Iterator<Item = (usize, usize)> {
        (0..DIRECT)
            .map(|index| (index, inode.pointer(index)))
            .chain(self.leaves.iter().flat_map(|(&leaf, index)| {
                index_pointers(&index.bytes)
                    .enumerate()
                    .map(move |(slot, ptr)| (DIRECT + leaf * INDIRECT_ENTRIES + slot, ptr))
            }))
            .filter(|&(_, ptr)| ptr != 0)
    }

    pub(super) fn allocated_blocks(&self, inode: &Inode) -> impl Iterator<Item = usize> {
        self.data_entries(inode)
            .map(|(_, ptr)| ptr)
            .chain(self.leaves.values().map(|index| index.block))
            .chain(core::iter::once(inode.pointer(DOUBLE_INDIRECT)))
            .filter(|&ptr| ptr != 0)
    }
}

fn index_pointers(bytes: &[u8]) -> impl Iterator<Item = usize> {
    (0..BLOCK)
        .step_by(POINTER_SIZE)
        .map(|offset| dword(bytes, offset))
}

impl Inode {
    pub(super) fn decode(bytes: &[u8]) -> Self {
        Self(bytes.to_vec())
    }
    pub(super) fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub(super) fn regular(inode_size: usize, permissions: u16, unix_time_secs: u32) -> Self {
        let mut inode = Self(vec![0; inode_size]);
        put16(&mut inode.0, 0, REGULAR | (permissions & 0o7777));
        put16(&mut inode.0, 26, 1);
        put32(&mut inode.0, 8, unix_time_secs);
        inode.touch(unix_time_secs);
        inode
    }

    pub(super) fn directory(size: usize, mode: u16, time: u32, block: usize) -> Result<Self> {
        let mut inode = Self::regular(size, mode, time);
        put16(&mut inode.0, 0, DIRECTORY | (mode & 0o777));
        put16(&mut inode.0, 26, 2);
        inode.add_pointer(0, block)?;
        inode.set_size(BLOCK);
        Ok(inode)
    }

    pub(super) fn add_child_dir(&mut self) -> Result<()> {
        let links = self.links().checked_add(1).ok_or(Error::TooLarge)?;
        put16(&mut self.0, 26, links);
        Ok(())
    }

    pub(super) fn set_size(&mut self, size: usize) {
        put32(&mut self.0, 4, size as u32);
    }
    pub(super) fn touch(&mut self, unix_time_secs: u32) {
        put32(&mut self.0, 12, unix_time_secs);
        put32(&mut self.0, 16, unix_time_secs);
    }
    fn sectors(&self) -> usize {
        dword(&self.0, 28)
    }

    pub(super) fn block_map(
        &self,
        layout: &Layout,
        mut block_used_fn: impl FnMut(usize) -> Result<bool>,
        device: &Device,
        range: Option<Range<usize>>,
    ) -> Result<BlockMap> {
        self.validate()?;
        let file_blocks = self.size().div_ceil(BLOCK);
        let mut claimed = BTreeSet::new();
        let mut read_index_fn = |block| {
            if !layout.data_block(block) || !block_used_fn(block)? || !claimed.insert(block) {
                return Err(Error::InvalidVolume);
            }
            Ok(IndexBlock {
                block,
                bytes: device.read(block)?,
            })
        };
        let includes_leaf_fn = |leaf| {
            range.as_ref().is_none_or(|range| {
                let start = DIRECT + leaf * INDIRECT_ENTRIES;
                !range.is_empty() && start < range.end && range.start < start + INDIRECT_ENTRIES
            })
        };
        let mut leaves = BTreeMap::new();
        let single = self.pointer(SINGLE_INDIRECT);
        if single != 0 && includes_leaf_fn(0) {
            if file_blocks <= DIRECT {
                return Err(Error::InvalidVolume);
            }
            leaves.insert(0, read_index_fn(single)?);
        }
        let double = self.pointer(DOUBLE_INDIRECT);
        if double != 0
            && range
                .as_ref()
                .is_none_or(|range| !range.is_empty() && range.end > DIRECT + INDIRECT_ENTRIES)
        {
            if file_blocks <= DIRECT + INDIRECT_ENTRIES {
                return Err(Error::InvalidVolume);
            }
            let root = read_index_fn(double)?;
            for (slot, block) in index_pointers(&root.bytes).enumerate() {
                if block != 0 {
                    let leaf = slot + 1;
                    if DIRECT + leaf * INDIRECT_ENTRIES >= file_blocks {
                        return Err(Error::InvalidVolume);
                    }
                    if includes_leaf_fn(leaf) {
                        leaves.insert(leaf, read_index_fn(block)?);
                    }
                }
            }
        }
        let map = BlockMap { leaves };
        if self.kind() == DIRECTORY {
            for index in 0..file_blocks {
                if self.pointer(index) == 0 {
                    return Err(Error::InvalidVolume);
                }
            }
        }
        for (index, ptr) in map.data_entries(self) {
            if !layout.data_block(ptr)
                || !block_used_fn(ptr)?
                || index >= file_blocks
                || !claimed.insert(ptr)
            {
                return Err(Error::InvalidVolume);
            }
        }
        if range.is_none() && claimed.len() * SECTORS_PER_BLOCK != self.sectors() {
            return Err(Error::InvalidVolume);
        }
        Ok(map)
    }

    pub(super) fn links(&self) -> u16 {
        word(self.bytes(), 26)
    }

    pub(super) fn mode(&self) -> u16 {
        word(&self.0, 0)
    }

    pub(super) fn set_permissions(&mut self, permissions: u16, unix_time_secs: u32) {
        let mode = self.kind() | (permissions & 0o7777);
        put16(&mut self.0, 0, mode);
        put32(&mut self.0, 12, unix_time_secs);
    }

    pub(super) fn kind(&self) -> u16 {
        word(&self.0, 0) & 0xf000
    }
    pub(super) fn size(&self) -> usize {
        dword(&self.0, 4)
    }
    pub(super) fn pointer(&self, index: usize) -> usize {
        dword(&self.0, 40 + 4 * index)
    }
    pub(super) fn add_pointer(&mut self, index: usize, block: usize) -> Result<()> {
        self.account_block()?;
        put32(&mut self.0, 40 + 4 * index, block as u32);
        Ok(())
    }

    pub(super) fn account_block(&mut self) -> Result<()> {
        let sectors = (self.sectors() as u32)
            .checked_add(SECTORS_PER_BLOCK as u32)
            .ok_or(Error::InvalidVolume)?;
        put32(&mut self.0, 28, sectors);
        Ok(())
    }

    pub(super) fn unaccount_block(&mut self) -> Result<()> {
        let sectors = (self.sectors() as u32)
            .checked_sub(SECTORS_PER_BLOCK as u32)
            .ok_or(Error::InvalidVolume)?;
        put32(&mut self.0, 28, sectors);
        Ok(())
    }

    pub(super) fn clear_pointer(&mut self, index: usize) {
        put32(&mut self.0, 40 + 4 * index, 0);
    }

    pub(super) fn validate(&self) -> Result<()> {
        if !matches!(self.kind(), REGULAR | DIRECTORY)
            || self.size() > MAX_FILE_SIZE
            || (self.kind() == DIRECTORY
                && (self.size() > BLOCK * DIRECT
                    || self.pointer(SINGLE_INDIRECT) != 0
                    || self.pointer(DOUBLE_INDIRECT) != 0))
            || (self.kind() == REGULAR && dword(&self.0, 108) != 0)
            || dword(&self.0, 32) != 0
            || dword(&self.0, 104) != 0
            || self.pointer(DOUBLE_INDIRECT + 1) != 0
        {
            return Err(Error::Unsupported);
        }
        if word(&self.0, 26) == 0
            || dword(&self.0, 20) != 0
            || (self.kind() == DIRECTORY
                && (self.size() == 0 || !self.size().is_multiple_of(BLOCK)))
        {
            return Err(Error::InvalidVolume);
        }
        Ok(())
    }
}

pub(super) struct Entry {
    pub(super) ino: usize,
    pub(super) len: usize,
    pub(super) name_len: usize,
}

impl Entry {
    pub(super) fn minimum_len(name_len: usize) -> usize {
        aster_vfs::ext2::minimum(name_len)
    }

    pub(super) fn parse(block: &[u8], pos: usize) -> Result<Self> {
        if block.len().min(BLOCK).saturating_sub(pos) < 8 {
            return Err(Error::InvalidVolume);
        }
        let ino = dword(block, pos);
        let len = usize::from(word(block, pos + 4));
        let name_len = usize::from(block[pos + 6]);
        if !aster_vfs::ext2::valid(ino != 0, name_len as u8, len, block.len().min(BLOCK) - pos) {
            return Err(Error::InvalidVolume);
        }
        Ok(Self { ino, len, name_len })
    }
}
