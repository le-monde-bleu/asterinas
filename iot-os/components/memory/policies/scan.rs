// SPDX-License-Identifier: MPL-2.0
/// Scan a bounded pool in either direction, skipping unsuitable regions.
pub struct Scan<const BYTES: usize, const UNIT: usize, const REVERSE: bool>;
impl<const B: usize, const U: usize, const R: bool> Placement for Scan<B, U, R> {
    fn propose(view: &impl FreeRegions, layout: Layout) -> Option<usize> {
        const {
            assert!(U.is_power_of_two() && B > 0 && B.is_multiple_of(U));
        }
        let mut offsets = (0..B).step_by(U);
        if R {
            offsets.rev().find(|&i| view.fits(i, layout))
        } else {
            offsets.find(|&i| view.fits(i, layout))
        }
    }
}
