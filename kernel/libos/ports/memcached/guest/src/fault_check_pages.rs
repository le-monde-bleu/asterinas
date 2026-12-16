// SPDX-License-Identifier: MPL-2.0
// Acceptance-only physical frame exhaustion. Preallocate bookkeeping before
// exhaustion and release all retained frames before attempting recovery.
use alloc::{sync::Arc, vec::Vec};
use ostd::{
    Error,
    mm::{FrameAllocOptions, PageFlags, UFrame, VmSpace},
};

pub(super) fn check() -> bool {
    let space = Arc::new(VmSpace::new());
    let mut held: Vec<UFrame> = Vec::with_capacity(1_100_000);
    let mut options = FrameAllocOptions::new();
    options.zeroed(false);
    let exhausted = loop {
        if held.len() == held.capacity() {
            break false;
        }
        match options.alloc_frame() {
            Ok(frame) => held.push(frame.into()),
            Err(Error::NoMemory) => break true,
            Err(_) => break false,
        }
    };
    let count = held.len();
    // The real allocator error must reach the mapping caller.
    let rejected = super::map_page(&space, 0x4000_0000, &[], 0, PageFlags::R).is_err();
    drop(held);
    let recovered = super::map_page(&space, 0x4000_0000, b"recovered", 0, PageFlags::R).is_ok();
    drop(space);
    ostd::early_println!(
        "REAL OOM frames={} exhausted={} map_rejected={} recovered={}",
        count,
        exhausted,
        rejected,
        recovered
    );
    exhausted && rejected && recovered
}
