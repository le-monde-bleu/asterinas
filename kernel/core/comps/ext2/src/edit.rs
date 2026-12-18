// SPDX-License-Identifier: MPL-2.0

use alloc::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    vec,
    vec::Vec,
};
use core::ops::Range;

use io_util::batch::IoBatch;

use super::{
    Access, Error, Ext2, Result,
    layout::{self, BlockMap, Entry, Group, IndexBlock, Inode},
};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum WriteOrder {
    Data,
    Indirect,
    DoubleIndirect,
    Allocation,
    InodeTable,
    Directory,
}

impl WriteOrder {
    fn phase(phase: aster_vfs::ext2::Phase) -> &'static [Self] {
        use aster_vfs::ext2::Phase;
        match phase {
            Phase::Data => &[Self::Data],
            Phase::Indirect => &[Self::Indirect, Self::DoubleIndirect],
            Phase::Metadata => &[Self::Allocation, Self::InodeTable, Self::Directory],
        }
    }
}

struct LocatedEntry {
    block: usize,
    offset: usize,
    previous: Option<usize>,
    entry: Entry,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CommitOrder {
    Standard,
    /// The new inode already exists on disk and the edit allocates no storage.
    ReplaceExisting,
}

#[derive(Clone, Copy)]
enum Allocation {
    Block,
    Inode,
}

impl Allocation {
    fn locations(self, group: Group) -> (usize, usize, usize) {
        match self {
            Self::Block => (
                group.block_bitmap,
                group.descriptor + 12,
                layout::SUPER + 12,
            ),
            Self::Inode => (
                group.inode_bitmap,
                group.descriptor + 14,
                layout::SUPER + 16,
            ),
        }
    }
}

/// A small operation-local overlay: a validation or allocation failure can
/// discard the whole edit before the first disk write.
pub(super) struct Edit<'a> {
    pub(super) fs: &'a mut Ext2,
    updates: BTreeMap<usize, (WriteOrder, Vec<u8>)>,
}

#[derive(Clone)]
pub(super) struct PreparedEdit(BTreeMap<usize, (WriteOrder, Vec<u8>)>);

impl PreparedEdit {
    pub(super) fn resume(self, fs: &mut Ext2) -> Result<Edit<'_>> {
        let mut edit = Edit::new(fs)?;
        edit.updates = self.0;
        Ok(edit)
    }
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

    pub(super) fn prepare(self) -> PreparedEdit {
        PreparedEdit(self.updates)
    }

    pub(super) fn read(&self, block: usize) -> Result<Vec<u8>> {
        if block >= self.fs.layout.blocks {
            return Err(Error::InvalidVolume);
        }
        match self.updates.get(&block) {
            Some((_, buf)) => Ok(buf.clone()),
            None => self.fs.read_block(block),
        }
    }

    pub(super) fn block_mut(&mut self, block: usize, order: WriteOrder) -> Result<&mut [u8]> {
        if block >= self.fs.layout.blocks {
            return Err(Error::InvalidVolume);
        }
        let (_, buf) = match self.updates.entry(block) {
            alloc::collections::btree_map::Entry::Vacant(entry) => {
                let data = if order == WriteOrder::Directory {
                    self.fs.read_directory_block(block)?
                } else {
                    self.fs.read_block(block)?
                };
                entry.insert((order, data))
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

    pub(super) fn overwrite_data_block(&mut self, block: usize, data: &[u8]) -> Result<()> {
        if block >= self.fs.layout.blocks || data.len() != layout::BLOCK {
            return Err(Error::InvalidVolume);
        }
        match self.updates.entry(block) {
            alloc::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert((WriteOrder::Data, data.to_vec()));
            }
            alloc::collections::btree_map::Entry::Occupied(mut entry) => {
                let (order, buf) = entry.get_mut();
                if *order != WriteOrder::Data {
                    return Err(Error::InvalidVolume);
                }
                buf.copy_from_slice(data);
            }
        }
        Ok(())
    }

    pub(super) fn inode(&self, ino: usize) -> Result<Inode> {
        let inode = self.load_inode(ino)?;
        if self.fs.access == Access::ReadOnly {
            self.block_map(&inode, None)?;
        }
        Ok(inode)
    }

    pub(super) fn load_inode(&self, ino: usize) -> Result<Inode> {
        let (block, pos) = self.allocated_inode_slot(ino)?;
        let inode = Inode::decode(&self.read(block)?[pos..pos + self.fs.layout.inode_size]);
        inode.validate()?;
        Ok(inode)
    }

    pub(super) fn load_inode_for_update(&mut self, ino: usize) -> Result<Inode> {
        let (block, pos) = self.allocated_inode_slot(ino)?;
        let size = self.fs.layout.inode_size;
        let buf = self.block_mut(block, WriteOrder::InodeTable)?;
        let inode = Inode::decode(&buf[pos..pos + size]);
        inode.validate()?;
        Ok(inode)
    }

    fn allocated_inode_slot(&self, ino: usize) -> Result<(usize, usize)> {
        let layout = &self.fs.layout;
        let (block, pos) = layout.inode_slot(ino)?;
        let (group, bit) = layout.inode_position(ino).ok_or(Error::InvalidVolume)?;
        if !layout::marked(&self.read(layout.groups[group].inode_bitmap)?, bit) {
            return Err(Error::InvalidVolume);
        }
        Ok((block, pos))
    }

    pub(super) fn block_map(&self, inode: &Inode, range: Option<Range<usize>>) -> Result<BlockMap> {
        let layout = &self.fs.layout;
        // Writable mounts have already checked every inode and allocation.
        // Read-only mounts still validate the full map before exposing its data.
        let range = match self.fs.access {
            Access::ReadWrite => range,
            Access::ReadOnly => None,
        };
        let mut bitmaps = BTreeMap::new();
        let block_used_fn = |block| {
            let (group, bit) = layout.block_position(block).ok_or(Error::InvalidVolume)?;
            let bitmap = match bitmaps.entry(group) {
                alloc::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                alloc::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(self.read(layout.groups[group].block_bitmap)?)
                }
            };
            Ok(layout::marked(bitmap, bit))
        };
        inode.block_map(layout, block_used_fn, &self.fs.device, range)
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

    fn read_directory(&self, block: usize) -> Result<Vec<u8>> {
        match self.updates.get(&block) {
            Some((WriteOrder::Directory, data)) => Ok(data.clone()),
            Some(_) => Err(Error::InvalidVolume),
            None => self.fs.read_directory_block(block),
        }
    }

    fn find_entry(&self, dir: &Inode, name: &[u8]) -> Result<Option<LocatedEntry>> {
        for index in 0..dir.size() / layout::BLOCK {
            let pointer = dir.pointer(index);
            let block = self.read_directory(pointer)?;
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
        self.insert_typed(dir, name, ino, 1)
    }

    // Build all directory state in one edit. No name is visible on failure
    // before commit. Device failures retain the existing dirty-volume policy.
    pub(super) fn mkdir(mut self, name: &[u8], mode: u16, time: u32) -> Result<()> {
        let mut root = self.inode(layout::ROOT)?;
        if self.lookup(&root, name)?.is_some() { return Err(Error::AlreadyExists); }
        let ino = self.allocate_inode()?;
        let (index, _) = self.fs.layout.inode_position(ino).ok_or(Error::InvalidVolume)?;
        let at = self.fs.layout.groups[index].descriptor + 16;
        let desc = self.block_mut(layout::GROUP_DESC_BLOCK, WriteOrder::Allocation)?;
        let count = layout::word(desc, at).checked_add(1).ok_or(Error::InvalidVolume)?;
        layout::put16(desc, at, count);
        let block = self.allocate_block(WriteOrder::Directory)?;
        let child = Inode::directory(self.fs.layout.inode_size, mode, time, block)?;
        let buf = self.block_mut(block, WriteOrder::Directory)?;
        buf.fill(0);
        write_entry(buf, 0, 12, b".", ino, 2);
        write_entry(buf, 12, layout::BLOCK - 12, b"..", layout::ROOT, 2);
        self.save_inode(ino, &child)?;
        self.insert_typed(&mut root, name, ino, 2)?;
        root.add_child_dir()?;
        root.touch(time);
        self.save_inode(layout::ROOT, &root)?;
        self.commit(time)
    }

    fn insert_typed(&mut self, dir: &mut Inode, name: &[u8], ino: usize, ty: u8) -> Result<()> {
        let count = dir.size() / layout::BLOCK;
        let needed = Entry::minimum_len(name.len());
        for index in 0..count {
            let ptr = dir.pointer(index);
            let block = self.read_directory(ptr)?;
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
                    write_entry(dest, pos + used, entry.len - used, name, ino, ty);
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
            ty,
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

    /// Repoints a regular-file directory entry at another regular-file inode.
    pub(super) fn replace_regular_file_entry(
        &mut self,
        dir: &Inode,
        name: &[u8],
        ino: usize,
    ) -> Result<()> {
        let entry = self.find_entry(dir, name)?.ok_or(Error::NotFound)?;
        let block = self.block_mut(entry.block, WriteOrder::Directory)?;
        layout::put32(block, entry.offset, ino as u32);
        Ok(())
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
        let (group, bit) = volume.inode_position(ino).ok_or(Error::InvalidVolume)?;
        let group = volume.groups[group];
        self.block_mut(block, WriteOrder::InodeTable)?[pos..pos + size].fill(0);
        self.update_allocation(group, bit, Allocation::Inode, false)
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
        let volume = &self.fs.layout;
        let (group, bit) = volume.block_position(block).ok_or(Error::InvalidVolume)?;
        self.update_allocation(volume.groups[group], bit, Allocation::Block, false)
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
        let (index, group) = self.find_free_group(Allocation::Inode)?;
        let entries = self.read_allocation_block(group.inode_bitmap)?;
        let layout = &self.fs.layout;
        let first_bit = if index == 0 { layout.first_ino - 1 } else { 0 };
        let bit = layout::first_clear_bit(&entries, first_bit..layout.inodes_per_group)
            .ok_or(Error::InvalidVolume)?;
        let ino = index * layout.inodes_per_group + bit + 1;
        self.update_allocation(group, bit, Allocation::Inode, true)?;
        Ok(ino)
    }

    pub(super) fn allocate_block(&mut self, order: WriteOrder) -> Result<usize> {
        let (_, group) = self.find_free_group(Allocation::Block)?;
        let entries = self.read_allocation_block(group.block_bitmap)?;
        let (_, group_at, super_at) = Allocation::Block.locations(group);
        let desc = self.read_allocation_block(layout::GROUP_DESC_BLOCK)?;
        let sb = self.read_allocation_block(0)?;
        let free = usize::from(layout::word(&desc, group_at));
        let total = layout::dword(&sb, super_at) as usize;
        let bit = aster_vfs::ext2::allocate(1, group.end - group.start, free, total, |_| {
            layout::first_clear_bit(&entries, 0..group.end - group.start)
        }).ok_or(Error::InvalidVolume)?;
        let block = group.start + bit;
        if !group.data_block(block) {
            return Err(Error::InvalidVolume);
        }
        self.update_allocation(group, bit, Allocation::Block, true)?;
        self.updates.insert(block, (order, vec![0; layout::BLOCK]));
        Ok(block)
    }

    fn read_allocation_block(&self, block: usize) -> Result<Cow<'_, [u8]>> {
        match self.updates.get(&block) {
            Some((_, bytes)) => Ok(Cow::Borrowed(bytes)),
            None => Ok(Cow::Owned(self.fs.read_block(block)?)),
        }
    }

    fn find_free_group(&self, allocation: Allocation) -> Result<(usize, Group)> {
        let descriptors = self.read_allocation_block(layout::GROUP_DESC_BLOCK)?;
        self.fs
            .layout
            .groups
            .iter()
            .copied()
            .enumerate()
            .find(|&(_, group)| {
                let (_, descriptor_at, _) = allocation.locations(group);
                layout::word(&descriptors, descriptor_at) != 0
            })
            .ok_or(Error::NoSpace)
    }

    fn update_allocation(
        &mut self,
        group: Group,
        bit: usize,
        allocation: Allocation,
        allocated: bool,
    ) -> Result<()> {
        let (bitmap, group_at, super_at) = allocation.locations(group);
        let bitmap = self.block_mut(bitmap, WriteOrder::Allocation)?;
        if layout::marked(bitmap, bit) == allocated {
            return Err(Error::InvalidVolume);
        }
        bitmap[bit / 8] ^= 1 << (bit % 8);

        let descriptors = self.block_mut(layout::GROUP_DESC_BLOCK, WriteOrder::Allocation)?;
        let old_free = layout::word(descriptors, group_at);
        let new_free = if allocated {
            old_free.checked_sub(1)
        } else {
            old_free.checked_add(1)
        }
        .ok_or(Error::InvalidVolume)?;
        layout::put16(descriptors, group_at, new_free);
        let sb = self.block_mut(0, WriteOrder::Allocation)?;
        let total = layout::dword(sb, super_at) as u32;
        let new_total = if allocated {
            total.checked_sub(1)
        } else {
            total.checked_add(1)
        }
        .ok_or(Error::InvalidVolume)?;
        layout::put32(sb, super_at, new_total);
        Ok(())
    }

    /// Keep the primary superblock marked unclean until every block of this
    /// edit is durable. A failed device write can have partially completed.
    pub(super) fn commit(self, unix_time_secs: u32) -> Result<()> {
        self.commit_ordered(unix_time_secs, CommitOrder::Standard)
    }

    /// Commit a replacement of an existing directory entry. The incoming
    /// inode is already durable and this edit allocates no blocks or inodes.
    pub(super) fn commit_replacement(self, unix_time_secs: u32) -> Result<()> {
        self.commit_ordered(unix_time_secs, CommitOrder::ReplaceExisting)
    }

    fn write_block_runs(&self, order: WriteOrder) -> Result<()> {
        // Limit temporary DMA usage even when the device accepts more segments.
        const MAX_BLOCKS_PER_BIO: usize = 16;
        let device = &self.fs.device;
        let max_blocks = device
            .0
            .metadata()
            .max_nr_segments_per_bio
            .clamp(1, MAX_BLOCKS_PER_BIO);
        // Allocation runs finish in ascending order before inode or directory writes.
        let max_pending = if order == WriteOrder::Data { 2 } else { 1 };
        let mut blocks = self
            .updates
            .iter()
            .filter(|(_, (pending_order, _))| *pending_order == order)
            .peekable();
        let mut run = Vec::new();
        let mut batch = IoBatch::new();
        while let Some((&first, (_, data))) = blocks.next() {
            run.push(data.as_slice());
            while run.len() < max_blocks {
                let Some((_, (_, data))) =
                    blocks.next_if(|(index, _)| **index == first + run.len())
                else {
                    break;
                };
                run.push(data.as_slice());
            }
            let submitted = device.submit_blocks(first, &run, &mut batch);
            run.clear();
            // Drain older requests even if allocating or queuing this run failed.
            if submitted.is_err() || batch.len() >= max_pending || blocks.peek().is_none() {
                let completed = batch.wait_all().map_err(|_| Error::Io);
                submitted?;
                completed?;
                batch = IoBatch::new();
            }
        }
        Ok(())
    }

    fn commit_ordered(mut self, unix_time_secs: u32, sequence: CommitOrder) -> Result<()> {
        let device = &self.fs.device;
        let per_commit = self.fs.options.clean_policy == super::CleanPolicy::PerCommit;
        let mut sb_update = self.updates.remove(&0).map(|(_, block)| block);
        if per_commit {
            let mut sb = self.fs.read_block(0)?;
            self.fs.poisoned = true;
            layout::put16(&mut sb, layout::STATE, 0);
            device.write(0, &sb)?;
            device.flush()?;
            if sb_update.is_none() {
                sb_update = Some(sb);
            }
        }
        self.fs.poisoned = true;
        if sequence == CommitOrder::ReplaceExisting {
            for (&index, (order, data)) in &self.updates {
                if *order == WriteOrder::Directory {
                    device.write(index, data)?;
                }
            }
            // Remove all directory references to the displaced inode before
            // releasing its storage. The volume stays marked unclean on error.
            device.flush()?;
        }
        aster_vfs::ext2::sync(|phase| -> Result<()> {
            for &order in WriteOrder::phase(phase) {
                if order == WriteOrder::Data
                    || (order == WriteOrder::Allocation && self.fs.options.merge_allocation_writes)
                {
                    self.write_block_runs(order)?;
                    continue;
                }
                if sequence == CommitOrder::ReplaceExisting && order == WriteOrder::Directory {
                    continue;
                }
                for (&index, (pending_order, data)) in &self.updates {
                    if *pending_order == order {
                        device.write(index, data)?;
                    }
                }
            }
            Ok(())
        })?;
        if per_commit {
            device.flush()?;
        }
        if let Some(sb) = &mut sb_update {
            layout::put32(sb, layout::LAST_WRITE_TIME, unix_time_secs);
            layout::put16(sb, layout::STATE, u16::from(per_commit));
            device.write(0, sb)?;
        }
        device.flush()?;
        // Publish only the final, durable metadata. Failed commits fence the mount.
        let metadata = self.fs.metadata.get_mut();
        let directory = self.fs.directory_block.get_mut();
        for (index, (order, data)) in self.updates {
            if directory.as_ref().is_some_and(|(block, _)| *block == index) {
                *directory = None;
            }
            match order {
                WriteOrder::Directory if self.fs.options.cache_directory_block => {
                    *directory = Some((index, data));
                }
                WriteOrder::InodeTable | WriteOrder::Allocation => metadata.insert(index, data),
                _ => {}
            }
        }
        if let Some(sb) = sb_update {
            metadata.insert(0, sb);
        }
        self.fs.last_write_time = Some(unix_time_secs);
        self.fs.poisoned = false;
        Ok(())
    }
}

fn write_entry(block: &mut [u8], pos: usize, len: usize, name: &[u8], ino: usize, ty: u8) {
    layout::put32(block, pos, ino as u32);
    layout::put16(block, pos + 4, len as u16);
    block[pos + 6] = name.len() as u8;
    block[pos + 7] = ty;
    block[pos + 8..pos + 8 + name.len()].copy_from_slice(name);
}
