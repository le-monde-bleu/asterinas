// SPDX-License-Identifier: MPL-2.0

//! Map a static ELF into the guest's user address space. The caller supplies
//! the image and owns the address space, including cleanup on load failure.

use ostd::mm::{PageFlags, VmSpace};
use xmas_elf::{ElfFile, program::Type};

use super::{HEAP, PAGE, map_page};

pub(super) fn load(space: &VmSpace, image: &[u8]) -> Result<(usize, usize, usize, usize), ()> {
    let elf = ElfFile::new(image).map_err(|_| ())?;
    let header = elf.header.pt2;
    let ph_offset = header.ph_offset() as usize;
    let phent = header.ph_entry_size() as usize;
    let phnum = header.ph_count() as usize;
    let ph_end = ph_offset.checked_add(phent * phnum).ok_or(())?;
    if phent != 56 || ph_offset % 8 != 0 || ph_end > image.len() {
        return Err(());
    }
    let entry = header.entry_point() as usize;
    let mut ph_address = None;
    let mut executable_entry = false;
    for segment in elf.program_iter() {
        let segment_type = segment.get_type();
        if matches!(segment_type, Ok(Type::Interp | Type::Dynamic)) {
            return Err(());
        }
        if segment_type != Ok(Type::Load) || segment.mem_size() == 0 {
            continue;
        }
        let start = segment.virtual_addr() as usize;
        let file_offset = segment.offset() as usize;
        let file_end = file_offset
            .checked_add(segment.file_size() as usize)
            .ok_or(())?;
        let data_end = start.checked_add(segment.file_size() as usize).ok_or(())?;
        let memory_end = start.checked_add(segment.mem_size() as usize).ok_or(())?;
        if file_end > image.len() || data_end > memory_end || start < PAGE || memory_end > HEAP {
            return Err(());
        }
        if ph_offset >= file_offset && ph_end <= file_end {
            ph_address = Some(start + ph_offset - file_offset);
        }
        let access = segment.flags();
        let mut flags = PageFlags::empty();
        flags.set(PageFlags::R, access.is_read());
        flags.set(PageFlags::W, access.is_write());
        flags.set(PageFlags::X, access.is_execute());
        if flags.contains(PageFlags::W | PageFlags::X) {
            return Err(());
        }
        executable_entry |= access.is_execute() && (start..data_end).contains(&entry);

        for address in (start / PAGE * PAGE..memory_end).step_by(PAGE) {
            let segment_start = start.max(address);
            let segment_end = data_end.min(address + PAGE);
            if segment_start < segment_end {
                let from = file_offset + segment_start - start;
                let until = from + segment_end - segment_start;
                map_page(
                    space,
                    address,
                    &image[from..until],
                    segment_start - address,
                    flags,
                )?;
            } else {
                map_page(space, address, &[], 0, flags)?;
            }
        }
    }
    if !executable_entry {
        return Err(());
    }
    Ok((entry, ph_address.ok_or(())?, phent, phnum))
}
