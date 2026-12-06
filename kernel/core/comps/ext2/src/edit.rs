// SPDX-License-Identifier: MPL-2.0

use alloc::{
    collections::{BTreeMap, BTreeSet},
    vec,
    vec::Vec,
};
use core::ops::Range;

use super::{
    Access, Error, Ext2, Result,
    layout::{self, BlockMap, Entry, IndexBlock, Inode},
};

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum WriteOrder {
    Data,
    // Commit sorts by this order. Write leaves before the roots that refer to them.
    Indirect,
    DoubleIndirect,
    Allocation,
    InodeTable,
    Directory,
}

struct LocatedEntry {
    block: usize,
    offset: usize,
    previous: Option<usize>,
    entry: Entry,
}

/// A small operation-local overlay: a validation or allocation failure can
/// discard the whole edit before the first disk write.
pub(super) struct Edit<'a> {
    pub(super) fs: &'a mut Ext2,
    updates: BTreeMap<usize, (WriteOrder, Vec<u8>)>,
}

impl<'a> Edit<'a> {
    pub(super) fn new(fs: &'a mut Ext2) -> Result<Self> {
        if fs.poisoned {
            return Err(Error::Io);
        }
        Ok(Self {
            fs,
            updates: BTreeMap::new(),
        })
    }

    pub(super) fn read(&self, block: usize) -> Result<Vec<u8>> {
        if block >= self.fs.layout.blocks {
            return Err(Error::InvalidVolume);
        }
        match self.updates.get(&block) {
            Some((_, buf)) => Ok(buf.clone()),
            None => self.fs.device.read(block),
        }
    }

    pub(super) fn block_mut(&mut self, block: usize, order: WriteOrder) -> Result<&mut [u8]> {
        if block >= self.fs.layout.blocks {
            return Err(Error::InvalidVolume);
        }
        let (_, buf) = match self.updates.entry(block) {
            alloc::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert((order, self.fs.device.read(block)?))
            }
            alloc::collections::btree_map::Entry::Occupied(entry) => {
                if entry.get().0 != order {
                    return Err(Error::InvalidVolume);
                }
                entry.into_mut()
            }
        };
        Ok(buf)
    }

    pub(super) fn inode(&self, ino: usize) -> Result<Inode> {
        let inode = self.load_inode(ino)?;
        if self.fs.access == Access::ReadOnly {
            self.block_map(&inode, None)?;
        }
        Ok(inode)
    }

    pub(super) fn load_inode(&self, ino: usize) -> Result<Inode> {
        let layout = &self.fs.layout;
        let (block, pos) = layout.inode_slot(ino)?;
        if !layout::marked(&self.read(layout.inode_bitmap)?, ino - 1) {
            return Err(Error::InvalidVolume);
        }
        let inode = Inode::decode(&self.read(block)?[pos..pos + layout.inode_size]);
        inode.validate()?;
        Ok(inode)
    }

    pub(super) fn block_map(&self, inode: &Inode, range: Option<Range<usize>>) -> Result<BlockMap> {
        let layout = &self.fs.layout;
        // Writable mounts have already checked every inode and allocation.
        // Read-only mounts still validate the full map before exposing its data.
        let range = match self.fs.access {
            Access::ReadWrite => range,
            Access::ReadOnly => None,
        };
        inode.block_map(
            layout,
            &self.read(layout.block_bitmap)?,
            &self.fs.device,
            range,
        )
    }

    pub(super) fn save_inode(&mut self, ino: usize, inode: &Inode) -> Result<()> {
        let (block, pos) = self.fs.layout.inode_slot(ino)?;
        self.block_mut(block, WriteOrder::InodeTable)?[pos..pos + inode.bytes().len()]
            .copy_from_slice(inode.bytes());
        Ok(())
    }

    pub(super) fn directory_with_id(&self, parent: &str) -> Result<(usize, Inode)> {
        let mut ino = layout::ROOT;
        let mut dir = self.inode(ino)?;
        for name in parent.split('/').filter(|s| !s.is_empty()) {
            ino = self.lookup(&dir, name.as_bytes())?.ok_or(Error::NotFound)?;
            dir = self.inode(ino)?;
            if dir.kind() != layout::DIRECTORY {
                return Err(Error::NotDirectory);
            }
        }
        Ok((ino, dir))
    }

    pub(super) fn directory(&self, parent: &str) -> Result<Inode> {
        self.directory_with_id(parent).map(|(_, dir)| dir)
    }

    pub(super) fn lookup(&self, dir: &Inode, name: &[u8]) -> Result<Option<usize>> {
        Ok(self.find_entry(dir, name)?.map(|found| found.entry.ino))
    }

    fn find_entry(&self, dir: &Inode, name: &[u8]) -> Result<Option<LocatedEntry>> {
        for index in 0..dir.size() / layout::BLOCK {
            let pointer = dir.pointer(index);
            let block = self.read(pointer)?;
            let mut pos = 0;
            let mut previous = None;
            while pos < layout::BLOCK {
                let entry = Entry::parse(&block, pos)?;
                if entry.ino > self.fs.layout.inodes {
                    return Err(Error::InvalidVolume);
                }
                if entry.ino != 0 && &block[pos + 8..pos + 8 + entry.name_len] == name {
                    return Ok(Some(LocatedEntry {
                        block: pointer,
                        offset: pos,
                        previous,
                        entry,
                    }));
                }
                previous = Some(pos);
                pos += entry.len;
            }
        }
        Ok(None)
    }

    pub(super) fn insert(&mut self, dir: &mut Inode, name: &[u8], ino: usize) -> Result<()> {
        let count = dir.size() / layout::BLOCK;
        let needed = Entry::minimum_len(name.len());
        for index in 0..count {
            let ptr = dir.pointer(index);
            let block = self.read(ptr)?;
            let mut pos = 0;
            while pos < layout::BLOCK {
                let entry = Entry::parse(&block, pos)?;
                let used = if entry.ino == 0 {
                    0
                } else {
                    Entry::minimum_len(entry.name_len)
                };
                if entry.len - used >= needed {
                    let dest = self.block_mut(ptr, WriteOrder::Directory)?;
                    if used != 0 {
                        layout::put16(dest, pos + 4, used as u16);
                    }
                    write_entry(dest, pos + used, entry.len - used, name, ino);
                    return Ok(());
                }
                pos += entry.len;
            }
        }
        if count == layout::DIRECT {
            return Err(Error::TooLarge);
        }
        let ptr = self.allocate_block(WriteOrder::Directory)?;
        dir.add_pointer(count, ptr)?;
        dir.set_size((count + 1) * layout::BLOCK);
        write_entry(
            self.block_mut(ptr, WriteOrder::Directory)?,
            0,
            layout::BLOCK,
            name,
            ino,
        );
        Ok(())
    }

    pub(super) fn remove_entry(&mut self, dir: &Inode, name: &[u8]) -> Result<usize> {
        let LocatedEntry {
            block,
            offset,
            previous,
            entry,
        } = self.find_entry(dir, name)?.ok_or(Error::NotFound)?;
        let data = self.block_mut(block, WriteOrder::Directory)?;
        let mut end = offset + entry.len;
        while end < layout::BLOCK {
            let next = Entry::parse(data, end)?;
            if next.ino != 0 {
                break;
            }
            end += next.len;
        }
        // Extend the preceding record to make the released space reusable.
        // The first record in a block stays as an unused record.
        data[offset..end].fill(0);
        let start = previous.unwrap_or(offset);
        layout::put16(data, start + 4, (end - start) as u16);
        Ok(entry.ino)
    }

    pub(super) fn free_file(&mut self, ino: usize) -> Result<()> {
        let inode = self.load_inode(ino)?;
        let map = self.block_map(&inode, None)?;
        if inode.kind() != layout::REGULAR {
            return Err(Error::NotFile);
        }
        if ino < self.fs.layout.first_ino || inode.links() != 1 {
            return Err(Error::Unsupported);
        }
        for block in map.allocated_blocks(&inode) {
            self.free_block(block)?;
        }
        let volume = &self.fs.layout;
        let (block, pos) = volume.inode_slot(ino)?;
        let size = volume.inode_size;
        let inode_bitmap = volume.inode_bitmap;
        self.block_mut(block, WriteOrder::InodeTable)?[pos..pos + size].fill(0);
        self.update_allocation(inode_bitmap, ino - 1, 14, layout::SUPER + 16, false)
    }

    pub(super) fn discard_file_blocks(
        &mut self,
        inode: &mut Inode,
        map: &mut BlockMap,
        keep: usize,
    ) -> Result<()> {
        let removed: Vec<_> = map
            .data_entries(inode)
            .filter(|&(index, _)| index >= keep)
            .collect();
        let mut changed_leaves = BTreeSet::new();
        for (index, ptr) in removed {
            if index < layout::DIRECT {
                inode.clear_pointer(index);
            } else {
                let (leaf, byte_offset) = BlockMap::locate(index);
                let index = map.leaves.get_mut(&leaf).ok_or(Error::InvalidVolume)?;
                layout::put32(&mut index.bytes, byte_offset, 0);
                changed_leaves.insert(leaf);
            }
            inode.unaccount_block()?;
            self.free_block(ptr)?;
        }
        let empty: Vec<_> = map
            .leaves
            .iter()
            .filter(|(_, index)| index.bytes.iter().all(|&byte| byte == 0))
            .map(|(&leaf, index)| (leaf, index.block))
            .collect();
        let root = inode.pointer(layout::DOUBLE_INDIRECT);
        let keep_root =
            map.leaves.range(1..).count() != empty.iter().filter(|&&(leaf, _)| leaf != 0).count();
        for (leaf, block) in empty {
            map.leaves.remove(&leaf);
            changed_leaves.remove(&leaf);
            if leaf == 0 {
                inode.clear_pointer(layout::SINGLE_INDIRECT);
            } else if keep_root {
                let staged = self.block_mut(root, WriteOrder::DoubleIndirect)?;
                layout::put32(staged, BlockMap::child_offset(leaf), 0);
            }
            inode.unaccount_block()?;
            self.free_block(block)?;
        }
        if root != 0 && !keep_root {
            inode.clear_pointer(layout::DOUBLE_INDIRECT);
            inode.unaccount_block()?;
            self.free_block(root)?;
        }
        for leaf in changed_leaves {
            let index = map.leaves.get(&leaf).ok_or(Error::InvalidVolume)?;
            self.updates
                .insert(index.block, (WriteOrder::Indirect, index.bytes.clone()));
        }
        Ok(())
    }

    fn free_block(&mut self, block: usize) -> Result<()> {
        self.update_allocation(
            self.fs.layout.block_bitmap,
            block,
            12,
            layout::SUPER + 12,
            false,
        )
    }

    pub(super) fn allocate_file_block(
        &mut self,
        inode: &mut Inode,
        map: &mut BlockMap,
        index: usize,
    ) -> Result<usize> {
        let data = self.allocate_block(WriteOrder::Data)?;
        if index < layout::DIRECT {
            inode.add_pointer(index, data)?;
        } else {
            let (leaf, byte_offset) = BlockMap::locate(index);
            let leaf = match map.leaves.entry(leaf) {
                alloc::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                alloc::collections::btree_map::Entry::Vacant(entry) => {
                    let block = self.allocate_block(WriteOrder::Indirect)?;
                    if leaf == 0 {
                        inode.add_pointer(layout::SINGLE_INDIRECT, block)?;
                    } else {
                        let mut root = inode.pointer(layout::DOUBLE_INDIRECT);
                        if root == 0 {
                            root = self.allocate_block(WriteOrder::DoubleIndirect)?;
                            inode.add_pointer(layout::DOUBLE_INDIRECT, root)?;
                        }
                        inode.account_block()?;
                        let staged = self.block_mut(root, WriteOrder::DoubleIndirect)?;
                        layout::put32(staged, BlockMap::child_offset(leaf), block as u32);
                    }
                    entry.insert(IndexBlock {
                        block,
                        bytes: vec![0; layout::BLOCK],
                    })
                }
            };
            inode.account_block()?;
            layout::put32(&mut leaf.bytes, byte_offset, data as u32);
            let staged = self.block_mut(leaf.block, WriteOrder::Indirect)?;
            layout::put32(staged, byte_offset, data as u32);
        }
        Ok(data)
    }

    pub(super) fn allocate_inode(&mut self) -> Result<usize> {
        let bitmap = self.fs.layout.inode_bitmap;
        let entries = self.read(bitmap)?;
        let ino = (self.fs.layout.first_ino..=self.fs.layout.inodes)
            .find(|&ino| !layout::marked(&entries, ino - 1))
            .ok_or(Error::NoSpace)?;
        self.update_allocation(bitmap, ino - 1, 14, layout::SUPER + 16, true)?;
        Ok(ino)
    }

    pub(super) fn allocate_block(&mut self, order: WriteOrder) -> Result<usize> {
        let layout = &self.fs.layout;
        let bitmap = layout.block_bitmap;
        let entries = self.read(bitmap)?;
        let block = (2..layout.blocks)
            .find(|&b| layout.data_block(b) && !layout::marked(&entries, b))
            .ok_or(Error::NoSpace)?;
        self.update_allocation(bitmap, block, 12, layout::SUPER + 12, true)?;
        self.updates.insert(block, (order, vec![0; layout::BLOCK]));
        Ok(block)
    }

    fn update_allocation(
        &mut self,
        bitmap: usize,
        bit: usize,
        group_at: usize,
        super_at: usize,
        allocated: bool,
    ) -> Result<()> {
        let bitmap = self.block_mut(bitmap, WriteOrder::Allocation)?;
        if layout::marked(bitmap, bit) == allocated {
            return Err(Error::InvalidVolume);
        }
        bitmap[bit / 8] ^= 1 << (bit % 8);

        let group = self.block_mut(1, WriteOrder::Allocation)?;
        let old_free = layout::word(group, group_at);
        let new_free = if allocated {
            old_free.checked_sub(1)
        } else {
            old_free.checked_add(1)
        }
        .ok_or(Error::InvalidVolume)?;
        layout::put16(group, group_at, new_free);
        let sb = self.block_mut(0, WriteOrder::Allocation)?;
        if layout::dword(sb, super_at) != usize::from(old_free) {
            return Err(Error::InvalidVolume);
        }
        layout::put32(sb, super_at, u32::from(new_free));
        Ok(())
    }

    /// Keep the primary superblock marked unclean until every block of this
    /// edit is durable. A failed device write can have partially completed.
    pub(super) fn commit(mut self, unix_time_secs: u32) -> Result<()> {
        let device = &self.fs.device;
        let mut sb = device.read(0)?;
        self.fs.poisoned = true;
        layout::put16(&mut sb, layout::STATE, 0);
        device.write(0, &sb)?;
        device.flush()?;
        if let Some((_, updated)) = self.updates.remove(&0) {
            sb = updated;
        }
        let mut writes: Vec<_> = self.updates.into_iter().collect();
        writes.sort_unstable_by_key(|(index, (order, _))| (*order, *index));
        for (index, (_, data)) in writes {
            device.write(index, &data)?;
        }
        device.flush()?;
        layout::put32(&mut sb, layout::LAST_WRITE_TIME, unix_time_secs);
        layout::put16(&mut sb, layout::STATE, 1);
        device.write(0, &sb)?;
        device.flush()?;
        self.fs.poisoned = false;
        Ok(())
    }
}

fn write_entry(block: &mut [u8], pos: usize, len: usize, name: &[u8], ino: usize) {
    layout::put32(block, pos, ino as u32);
    layout::put16(block, pos + 4, len as u16);
    block[pos + 6] = name.len() as u8;
    block[pos + 7] = 1; // EXT2_FT_REG_FILE
    block[pos + 8..pos + 8 + name.len()].copy_from_slice(name);
}
