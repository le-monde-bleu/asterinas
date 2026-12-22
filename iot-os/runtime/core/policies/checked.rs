// SPDX-License-Identifier: MPL-2.0
// Composition adapter for device workloads which require a total placement
// policy whenever a free region exists. The pool still checks the generation.
pub(super) struct Checked<P, F>(core::marker::PhantomData<(P, F)>);
impl<P: iot_api::Placement, F: iot_api::Placement> iot_api::Placement for Checked<P, F> {
    fn propose(view: &impl iot_api::FreeRegions, layout: core::alloc::Layout) -> Option<usize> {
        P::propose(view, layout)
            .filter(|&offset| view.fits(offset, layout))
            .or_else(|| F::propose(view, layout))
    }
}
