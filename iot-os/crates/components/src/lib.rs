// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]

//! Built-in bounded policies. Neither queue tickets nor memory grants cross this boundary.
use core::alloc::Layout;

use iot_api::{FreeRegions, Ready};

pub fn first_fit(view: &impl FreeRegions, layout: Layout) -> Option<usize> {
    (0..256)
        .step_by(16)
        .find(|&offset| view.fits(offset, layout))
}

pub fn select(view: Ready<'_>) -> Option<usize> {
    if view.priority_order {
        view.priorities
            .iter()
            .enumerate()
            .min_by_key(|(_, p)| u8::MAX - **p)
            .map(|(i, _)| i)
    } else {
        (!view.priorities.is_empty()).then_some(0)
    }
}
