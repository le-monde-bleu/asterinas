// SPDX-License-Identifier: MPL-2.0
//! Single-space policy. Serialize range selection, installation and revocation.
//! No backend I/O or descriptor lookup while a page-table cursor is held.
use super::*;
use aster_vm_abi as abi;

pub(super) trait Lease: Send + Sync {
    fn sync(&self) -> Result<(), isize> { Ok(()) }
    #[cfg(feature = "ram-file")]
    fn shared_key(&self) -> Option<(u64, usize)> { None }
}

pub(super) struct Page {
    pub frame: UFrame,
    pub may_write: bool,
    pub lease: Option<Arc<dyn Lease>>,
}

#[derive(Default)]
struct Entry {
    read_only: bool,
    revoked: bool,
    lease: Option<Arc<dyn Lease>>,
}

pub(super) struct Memory {
    heap: usize,
    entries: BTreeMap<usize, Entry>,
}

fn protection(bits: usize) -> Result<PageFlags, isize> {
    // x86 write implies read. Guest mappings are never executable.
    match bits {
        0 => Ok(PageFlags::empty()),
        1 => Ok(PageFlags::R),
        2 | 3 => Ok(PageFlags::RW),
        _ => Err(-22),
    }
}

fn checked(addr: usize, len: usize, protect: bool) -> Result<core::ops::Range<usize>, isize> {
    let range = abi::interval(addr, len, PAGE, MMAP_END, protect)
        .map_err(|e| if protect && e == abi::Error::NoMemory { -12isize } else { -22 })?;
    if addr < MMAP && !range.is_empty() {
        return Err(if protect { -12 } else { -22 });
    }
    Ok(range)
}

impl Memory {
    pub(super) fn new() -> Self {
        Self { heap: HEAP, entries: BTreeMap::new() }
    }

    pub(super) fn brk(&mut self, space: &VmSpace, requested: usize) -> usize {
        if !(HEAP..=HEAP_END).contains(&requested) { return self.heap; }
        let Some((old, new)) = abi::heap_tail(self.heap, requested, PAGE) else { return self.heap };
        if new < old {
            unmap(space, new, old);
        } else if new > old && map_zeroed(space, old, new, PageFlags::RW).is_err() {
            return self.heap;
        }
        self.heap = requested;
        requested
    }

    fn vacant(&self, len: usize) -> Result<usize, isize> {
        let mut start = MMAP;
        for &address in self.entries.keys() {
            if address - start >= len { return Ok(start); }
            start = address + PAGE;
        }
        (MMAP_END - start >= len).then_some(start).ok_or(-12)
    }

    pub(super) fn mmap(&mut self, space: &VmSpace, _files: &descriptor::Files,
        [addr, size, bits, flags, fd, offset]: [usize; 6]) -> Result<usize, isize>
    {
        let len = abi::length(size, PAGE, stream_file::MAX_LEN)
            .map_err(|e| if e == abi::Error::Invalid { -22isize } else { -12 })?;
        let perms = protection(bits)?;
        if !offset.is_multiple_of(PAGE) { return Err(-22); }
        if flags == 0x32 && fd as i32 == -1 && offset == 0 && bits == 0
            && addr.is_multiple_of(PAGE) && addr >= HEAP
            && addr.checked_add(len).is_some_and(|end| end <= self.heap)
        {
            // musl's fixed heap guard is outside the general mapping arena.
            unmap(space, addr, addr + len);
            return Ok(addr);
        }
        if addr != 0 { return Err(-22); }
        let start = self.vacant(len)?;
        if matches!(flags, 0x21 | 0x22) && fd as i32 == -1 && offset == 0 {
            map_zeroed(space, start, start + len, perms).map_err(|_| -12isize)?;
            for page in (start..start + len).step_by(PAGE) {
                self.entries.insert(page, Entry::default());
            }
        } else {
            #[cfg(not(feature = "file-map"))]
            return Err(-19);
            #[cfg(feature = "file-map")]
            {
                if !matches!(flags, 1 | 2) { return Err(-22); }
                if !abi::valid_offset(offset, len) { return Err(-75); }
                let pages = _files.mapping(fd as i32, offset, size, flags == 1, bits & 2 != 0)?;
                if pages.len() != len / PAGE { return Err(-5); }
                for (i, page) in pages.iter().enumerate() {
                    let addr = start + i * PAGE;
                    #[cfg(feature = "rollback-check")]
                    let inject = fault_check::reject_map();
                    #[cfg(not(feature = "rollback-check"))]
                    let inject = false;
                    if inject || map_frame(space, addr, page.frame.clone(), perms).is_err() {
                        if i != 0 { unmap(space, start, addr); }
                        return Err(-12);
                    }
                }
                for (i, page) in pages.into_iter().enumerate() {
                    self.entries.insert(start + i * PAGE, Entry {
                        read_only: !page.may_write, revoked: false, lease: page.lease,
                    });
                }
            }
        }
        Ok(start)
    }

    pub(super) fn remove(&mut self, space: &VmSpace, addr: usize, len: usize) -> Result<usize, isize> {
        let range = checked(addr, len, false)?;
        // Revoke translations before releasing any backing references.
        unmap(space, range.start, range.end);
        for page in range.step_by(PAGE) { self.entries.remove(&page); }
        Ok(0)
    }

    // Caller holds the address-space lock through the subsequent size change.
    // Preflight writeback before revocation. Keep the VA reserved until munmap.
    #[cfg(feature = "ram-file")]
    pub(super) fn revoke_tail(&mut self, space: &VmSpace, inode: u64, size: usize)
        -> Result<(), isize>
    {
        let affected = |entry: &Entry| entry.lease.as_ref()
            .and_then(|lease| lease.shared_key())
            .is_some_and(|(id, at)| id == inode && at + PAGE > size);
        for entry in self.entries.values().filter(|e| affected(e)) {
            if !size.is_multiple_of(PAGE) { return Err(-16); }
            if let Some(lease) = &entry.lease { lease.sync()?; }
        }
        for (&addr, entry) in &mut self.entries {
            if !affected(entry) { continue; }
            unmap(space, addr, addr + PAGE);
            entry.revoked = true;
            entry.lease = None;
        }
        Ok(())
    }

    pub(super) fn protect(&self, space: &VmSpace, addr: usize, len: usize, bits: usize)
        -> Result<usize, isize>
    {
        let flags = protection(bits)?;
        let range = checked(addr, len, true)?;
        if range.is_empty() { return Ok(0); }
        for page in range.clone().step_by(PAGE) {
            let entry = self.entries.get(&page).ok_or(-12isize)?;
            if entry.revoked { return Err(-12); }
            if entry.read_only && bits & 2 != 0 { return Err(-13); }
        }
        let preempt = disable_preempt();
        let mut cursor = space.cursor_mut(&preempt, &range).map_err(|_| -14isize)?;
        for page in range.clone().step_by(PAGE) {
            cursor.jump(page).map_err(|_| -14isize)?;
            cursor.protect_next(PAGE, |current, _| *current = flags);
        }
        cursor.flusher().issue_tlb_flush(TlbFlushOp::for_range(range));
        cursor.flusher().dispatch_tlb_flush();
        Ok(0)
    }

    pub(super) fn sync(&self, addr: usize, len: usize, flags: usize) -> Result<usize, isize> {
        if flags != 4 { return Err(-22); } // MS_SYNC
        let range = checked(addr, len, true)?;
        for page in range.step_by(PAGE) {
            let entry = self.entries.get(&page).ok_or(-12isize)?;
            if entry.revoked { return Err(-12); }
            if let Some(lease) = &entry.lease {
                lease.sync()?;
            }
        }
        Ok(0)
    }
}
