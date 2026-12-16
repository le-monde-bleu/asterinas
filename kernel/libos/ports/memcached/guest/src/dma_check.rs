// SPDX-License-Identifier: MPL-2.0
//! Boot-time acceptance probe. No device owns this segment during the test.
use ostd::mm::{FrameAllocOptions, PAGE_SIZE, VmIo, dma::{DmaStream, FromAndToDevice}};

pub(super) fn check() -> Result<(), ()> {
    let segment = FrameAllocOptions::new().alloc_segment_with(2, |_| ()).map_err(|_| ())?;
    for pattern in 0..32u8 {
        // Each iteration must drop the mapping before remapping the segment.
        let stream = DmaStream::<FromAndToDevice>::map(segment.clone().into(), true).map_err(|_| ())?;
        let mut out = [0; 16];
        stream.write_bytes(PAGE_SIZE-8, &[pattern; 16]).map_err(|_| ())?;
        stream.sync_to_device(PAGE_SIZE-8..PAGE_SIZE+8).map_err(|_| ())?;
        stream.sync_from_device(PAGE_SIZE-8..PAGE_SIZE+8).map_err(|_| ())?;
        stream.read_bytes(PAGE_SIZE-8, &mut out).map_err(|_| ())?;
        if out != [pattern; 16] || stream.sync_to_device(0..2*PAGE_SIZE+1).is_ok()
            || stream.sync_from_device(0..2*PAGE_SIZE+1).is_ok() {
            return Err(());
        }
        drop(stream);
    }
    ostd::early_println!("DMA OK remaps=32 invalid_ranges=64");
    Ok(())
}
