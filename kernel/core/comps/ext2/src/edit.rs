// SPDX-License-Identifier: MPL-2.0

use alloc::{collections::BTreeMap, vec, vec::Vec};

use super::{
    Error, Ext2, Result,
    layout::{self, Entry, Inode},
};

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum WriteOrder {
    Data,
    Allocation,
    InodeTable,
    Directory,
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
        let layout = &self.fs.layout;
        let (block, pos) = layout.inode_slot(ino)?;
        if !layout::marked(&self.read(layout.inode_bitmap)?, ino - 1) {
            return Err(Error::InvalidVolume);
        }
        let inode = Inode::decode(&self.read(block)?[pos..pos + layout.inode_size]);
        inode.validate_blocks(layout, &self.read(layout.block_bitmap)?)?;
        Ok(inode)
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
        for index in 0..dir.size() / layout::BLOCK {
            let block = self.read(dir.pointer(index))?;
            let mut pos = 0;
            while pos < layout::BLOCK {
                let entry = Entry::parse(&block, pos)?;
                if entry.ino > self.fs.layout.inodes {
                    return Err(Error::InvalidVolume);
                }
                if entry.ino != 0 && &block[pos + 8..pos + 8 + entry.name_len] == name {
                    return Ok(Some(entry.ino));
                }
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

    pub(super) fn allocate_inode(&mut self) -> Result<usize> {
        let bitmap = self.fs.layout.inode_bitmap;
        let entries = self.read(bitmap)?;
        let ino = (self.fs.layout.first_ino..=self.fs.layout.inodes)
            .find(|&ino| !layout::marked(&entries, ino - 1))
            .ok_or(Error::NoSpace)?;
        self.reserve(bitmap, ino - 1, 14, layout::SUPER + 16)?;
        Ok(ino)
    }

    pub(super) fn allocate_block(&mut self, order: WriteOrder) -> Result<usize> {
        let layout = &self.fs.layout;
        let bitmap = layout.block_bitmap;
        let entries = self.read(bitmap)?;
        let block = (2..layout.blocks)
            .find(|&b| layout.data_block(b) && !layout::marked(&entries, b))
            .ok_or(Error::NoSpace)?;
        self.reserve(bitmap, block, 12, layout::SUPER + 12)?;
        self.updates.insert(block, (order, vec![0; layout::BLOCK]));
        Ok(block)
    }

    fn reserve(
        &mut self,
        bitmap: usize,
        bit: usize,
        group_at: usize,
        super_at: usize,
    ) -> Result<()> {
        let group = self.block_mut(1, WriteOrder::Allocation)?;
        let free = layout::word(group, group_at)
            .checked_sub(1)
            .ok_or(Error::InvalidVolume)?;
        layout::put16(group, group_at, free);
        let sb = self.block_mut(0, WriteOrder::Allocation)?;
        if layout::dword(sb, super_at) != usize::from(free) + 1 {
            return Err(Error::InvalidVolume);
        }
        layout::put32(sb, super_at, u32::from(free));
        self.block_mut(bitmap, WriteOrder::Allocation)?[bit / 8] |= 1 << (bit % 8);
        Ok(())
    }

    /// Keep the primary superblock layout::marked unclean until every block of this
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
