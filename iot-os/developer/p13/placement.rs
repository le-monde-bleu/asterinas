// SPDX-License-Identifier: MPL-2.0
use core::alloc::Layout;
use iot_api::{FreeRegions, Placement};
pub struct Plugin;
impl Placement for Plugin {
    fn propose(regions: &impl FreeRegions, layout: Layout) -> Option<usize> {
        (0..256)
            .step_by(16)
            .map(|i| (i + 64) % 256)
            .find(|&i| regions.fits(i, layout))
    }
}
