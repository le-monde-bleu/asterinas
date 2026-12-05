// SPDX-License-Identifier: MPL-2.0

//! The disk layout follows the superblock, group descriptor, inode and directory
//! records in Asterinas' fs/fs_impls/ext2. All fields below are little-endian.

use alloc::{vec, vec::Vec};

use super::{Device, Error, Result};

pub(super) const BLOCK: usize = 4096;
pub(super) const SECTORS_PER_BLOCK: usize = BLOCK / aster_block::SECTOR_SIZE;
pub(super) const SUPER: usize = 1024;
pub(super) const LAST_WRITE_TIME: usize = SUPER + 48;
pub(super) const STATE: usize = SUPER + 58;
pub(super) const DIRECT: usize = 12;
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

pub(super) struct Layout {
    pub(super) blocks: usize,
    pub(super) inodes: usize,
    pub(super) first_ino: usize,
    pub(super) block_bitmap: usize,
    pub(super) inode_bitmap: usize,
    inode_table: usize,
    table_end: usize,
    pub(super) inode_size: usize,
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

impl Layout {
    pub(super) fn parse(block0: &[u8], group: &[u8], sectors: usize) -> Result<Self> {
        let sb = &block0[SUPER..];
        if word(sb, 56) != 0xef53 {
            return Err(Error::InvalidVolume);
        }
        // Dynamic revision, one block group, FILETYPE entries. The compatible
        // feature mask is deliberately narrow for this read/write backend.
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
        let per_group = dword(sb, 32);
        let inodes = dword(sb, 0);
        let inode_size = usize::from(word(sb, 88));
        if blocks < 4
            || blocks > per_group
            || per_group > BLOCK * 8
            || dword(sb, 36) != per_group
            || blocks > sectors / SECTORS_PER_BLOCK
            || inodes < 11
            || inodes != dword(sb, 40)
            || inodes > BLOCK * 8
            || !(128..=BLOCK).contains(&inode_size)
            || !inode_size.is_power_of_two()
            || dword(sb, 84) != 11
        {
            return Err(Error::Unsupported);
        }
        let block_bitmap = dword(group, 0);
        let inode_bitmap = dword(group, 4);
        let inode_table = dword(group, 8);
        let table_end = inode_table
            .checked_add((inodes * inode_size).div_ceil(BLOCK))
            .ok_or(Error::InvalidVolume)?;
        let table = inode_table..table_end;
        if inode_table < 2
            || table_end > blocks
            || block_bitmap == inode_bitmap
            || [block_bitmap, inode_bitmap]
                .iter()
                .any(|&b| !(2..blocks).contains(&b) || table.contains(&b))
            || dword(sb, 12) != usize::from(word(group, 12))
            || dword(sb, 16) != usize::from(word(group, 14))
        {
            return Err(Error::InvalidVolume);
        }
        Ok(Self {
            blocks,
            inodes,
            first_ino: 11,
            block_bitmap,
            inode_bitmap,
            inode_table,
            table_end,
            inode_size,
        })
    }

    /// Verify the allocation maps once, before exposing a writable volume.
    /// Read each occupied inode-table block once. Each inode number is visited
    /// once, including files with several hard links.
    pub(super) fn verify_allocations(&self, device: &Device, sb: &[u8]) -> Result<()> {
        let blocks = device.read(self.block_bitmap)?;
        let inodes = device.read(self.inode_bitmap)?;
        let mut claimed = vec![0u8; self.blocks.div_ceil(8)];
        let mut free_inodes = 0;
        let mut regular_links = vec![None; self.inodes];
        let mut references = vec![0u32; self.inodes];
        let mut cached = None;
        let mut table = Vec::new();
        for ino in 1..=self.inodes {
            if !marked(&inodes, ino - 1) {
                if ino < self.first_ino {
                    return Err(Error::InvalidVolume);
                }
                free_inodes += 1;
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
            inode.validate_blocks(self, &blocks)?;
            if inode.kind() == REGULAR {
                regular_links[ino - 1] = Some(inode.links());
            }
            for index in 0..DIRECT {
                let ptr = inode.pointer(index);
                if ptr != 0 {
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
                                if entry.ino > self.inodes || !marked(&inodes, entry.ino - 1) {
                                    return Err(Error::InvalidVolume);
                                }
                                references[entry.ino - 1] += 1;
                            }
                            pos += entry.len;
                        }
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
        let mut free_blocks = 0;
        for block in 0..self.blocks {
            let expected = !self.data_block(block) || marked(&claimed, block);
            if marked(&blocks, block) != expected {
                return Err(Error::InvalidVolume);
            }
            if !expected {
                free_blocks += 1;
            }
        }
        if free_blocks != dword(sb, SUPER + 12) || free_inodes != dword(sb, SUPER + 16) {
            return Err(Error::InvalidVolume);
        }
        Ok(())
    }

    pub(super) fn data_block(&self, block: usize) -> bool {
        (2..self.blocks).contains(&block)
            && block != self.block_bitmap
            && block != self.inode_bitmap
            && !(self.inode_table..self.table_end).contains(&block)
    }

    pub(super) fn inode_slot(&self, ino: usize) -> Result<(usize, usize)> {
        if !(1..=self.inodes).contains(&ino) {
            return Err(Error::InvalidVolume);
        }
        let pos = (ino - 1) * self.inode_size;
        Ok((self.inode_table + pos / BLOCK, pos % BLOCK))
    }
}

pub(super) struct Inode(Vec<u8>);

impl Inode {
    pub(super) fn decode(bytes: &[u8]) -> Self {
        Self(bytes.to_vec())
    }
    pub(super) fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub(super) fn regular(inode_size: usize, unix_time_secs: u32) -> Self {
        let mut inode = Self(vec![0; inode_size]);
        put16(&mut inode.0, 0, REGULAR | 0o600);
        put16(&mut inode.0, 26, 1);
        put32(&mut inode.0, 8, unix_time_secs);
        inode.touch(unix_time_secs);
        inode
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

    pub(super) fn validate_blocks(&self, layout: &Layout, used: &[u8]) -> Result<()> {
        self.validate()?;
        let mut sectors = 0;
        for index in 0..DIRECT {
            let ptr = self.pointer(index);
            if ptr == 0 {
                if self.kind() == DIRECTORY && index < self.size() / BLOCK {
                    return Err(Error::InvalidVolume);
                }
                continue;
            }
            if !layout.data_block(ptr)
                || !marked(used, ptr)
                || index >= self.size().div_ceil(BLOCK)
                || (0..index).any(|prev| self.pointer(prev) == ptr)
            {
                return Err(Error::InvalidVolume);
            }
            sectors += SECTORS_PER_BLOCK;
        }
        if sectors != self.sectors() {
            return Err(Error::InvalidVolume);
        }
        Ok(())
    }

    pub(super) fn links(&self) -> u16 {
        word(self.bytes(), 26)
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
        let sectors = (dword(&self.0, 28) as u32)
            .checked_add(SECTORS_PER_BLOCK as u32)
            .ok_or(Error::InvalidVolume)?;
        put32(&mut self.0, 40 + 4 * index, block as u32);
        put32(&mut self.0, 28, sectors);
        Ok(())
    }

    pub(super) fn validate(&self) -> Result<()> {
        if !matches!(self.kind(), REGULAR | DIRECTORY)
            || self.size() > BLOCK * DIRECT
            || (self.kind() == REGULAR && dword(&self.0, 108) != 0)
            || dword(&self.0, 32) != 0
            || dword(&self.0, 104) != 0
            || (DIRECT..15).any(|i| self.pointer(i) != 0)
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
        (8 + name_len).next_multiple_of(4)
    }

    pub(super) fn parse(block: &[u8], pos: usize) -> Result<Self> {
        if BLOCK - pos < 8 {
            return Err(Error::InvalidVolume);
        }
        let ino = dword(block, pos);
        let len = usize::from(word(block, pos + 4));
        let name_len = usize::from(block[pos + 6]);
        if len < Self::minimum_len(name_len)
            || len % 4 != 0
            || len > BLOCK - pos
            || (ino != 0 && name_len == 0)
        {
            return Err(Error::InvalidVolume);
        }
        Ok(Self { ino, len, name_len })
    }
}
