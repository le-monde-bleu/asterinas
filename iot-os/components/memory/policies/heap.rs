// SPDX-License-Identifier: MPL-2.0
/// Upper bound for the slab classes used by a kernel heap. Zero selects pages only.
pub struct SlabThrough<const BYTES: usize>;
impl<const BYTES: usize> iot_api::SlabLimit for SlabThrough<BYTES> {
    const MAX: usize = BYTES;
}

pub struct RecentFirst;
impl iot_api::PartialOrder for RecentFirst {
    const OLDEST_FIRST: bool = false;
}

pub struct Rotate;
impl iot_api::PartialOrder for Rotate {
    const OLDEST_FIRST: bool = true;
}

pub struct ReleaseEmpty;
impl iot_api::Reclaim for ReleaseEmpty {
    const KEEP_ONE: bool = false;
}

pub struct KeepOne;
impl iot_api::Reclaim for KeepOne {
    const KEEP_ONE: bool = true;
}

/// Choose the smallest or largest suitable free run. Break ties by
/// lowest aligned offset. The owning kernel revalidates the proposal.
pub struct Fit<const BYTES: usize, const UNIT: usize, const LARGEST: bool>;
impl<const B: usize, const U: usize, const W: bool> Placement for Fit<B, U, W> {
    fn propose(view: &impl FreeRegions, layout: Layout) -> Option<usize> {
        const {
            assert!(U.is_power_of_two() && B > 0 && B.is_multiple_of(U));
        }
        let unit = Layout::from_size_align(U, U).ok()?;
        let mut best = None;
        let mut pos = 0;
        while pos < B {
            if !view.fits(pos, unit) {
                pos += U;
                continue;
            }
            let start = pos;
            let mut candidate = None;
            while pos < B && view.fits(pos, unit) {
                if candidate.is_none() && view.fits(pos, layout) {
                    candidate = Some(pos);
                }
                pos += U;
            }
            let length = pos - start;
            if let Some(offset) = candidate
                && best.is_none_or(|(n, _)| if W { length > n } else { length < n })
            {
                best = Some((length, offset));
            }
        }
        best.map(|(_, offset)| offset)
    }
}
