// SPDX-License-Identifier: MPL-2.0
use core::alloc::Layout;

use iot_api::{FreeRegions, PartialOrder, Placement, Reclaim, SlabLimit};

pub struct Plugin;
impl Placement for Plugin {
    fn propose(view: &impl FreeRegions, layout: Layout) -> Option<usize> {
        (0..256)
            .step_by(16)
            .rev()
            .find(|&offset| view.fits(offset, layout))
    }
}
impl SlabLimit for Plugin {
    const MAX: usize = 256;
}
impl PartialOrder for Plugin {
    const OLDEST_FIRST: bool = true;
}
impl Reclaim for Plugin {
    const KEEP_ONE: bool = false;
}
