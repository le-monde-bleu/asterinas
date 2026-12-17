// SPDX-License-Identifier: MPL-2.0

use alloc::vec::Vec;

use ostd::mm::{FrameAllocOptions, UFrame};

use super::PAGE;

pub(super) const MAX_LEN: usize = 64 * 1024 * 1024;

/// A temporary iperf3 stream file. The descriptor and name may disappear while
/// the address space still holds references to the mapped frames.
#[derive(Default)]
pub(super) struct StreamFile {
    frames: Vec<UFrame>,
    len: usize,
    mapped: usize,
}

impl StreamFile {
    pub(super) fn resize(&mut self, len: usize) -> Result<(), isize> {
        if len > MAX_LEN {
            return Err(-27);
        }
        // Any partial unmap keeps the lease until its final page is retired.
        if self.mapped != 0 && len != self.len {
            return Err(-16);
        }
        let count = len.div_ceil(PAGE);
        if count > self.frames.len() {
            let extra = count - self.frames.len();
            let mut new_frames = Vec::new();
            new_frames.try_reserve_exact(extra).map_err(|_| -12isize)?;
            self.frames.try_reserve_exact(extra).map_err(|_| -12isize)?;
            for _ in 0..extra {
                new_frames.push(
                    FrameAllocOptions::new()
                        .alloc_frame()
                        .map_err(|_| -12isize)?
                        .into(),
                );
            }
            self.frames.extend(new_frames);
        } else {
            self.frames.truncate(count);
        }
        // A user may have dirtied bytes past EOF in the final mapped page.
        // Do not expose them on growth, including growth within the same page.
        let boundary = len.min(self.len);
        if len != self.len && !boundary.is_multiple_of(PAGE) {
            use ostd::mm::VmIo;
            self.frames[boundary / PAGE].write_bytes(boundary % PAGE, &[0; PAGE][boundary % PAGE..])
                .map_err(|_| -5isize)?;
        }
        self.len = len;
        Ok(())
    }

    pub(super) fn frames(&self, length: usize) -> Result<&[UFrame], isize> {
        if length > self.len {
            return Err(-22);
        }
        Ok(&self.frames[..length.div_ceil(PAGE)])
    }

    pub(super) fn mark_mapped(&mut self) {
        self.mapped += 1;
    }

    pub(super) fn release_mapping(&mut self) {
        self.mapped -= 1;
    }
}
