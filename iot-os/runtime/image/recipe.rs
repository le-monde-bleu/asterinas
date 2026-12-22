// SPDX-License-Identifier: MPL-2.0

//! The image's composition root. Runtime migration switches between two
//! checked profiles without replacing the registered OSTD scheduler.
use iot_components::{Defer, Highest, Oldest, Schedule};

use crate::contract::{self, Ranked};

#[cfg(not(feature = "assembled"))]
include!("builtin.rs");
#[cfg(feature = "assembled")]
include!("system.rs");

/// Task extensions are installed with TaskOptions::data, never in OSTD's TCB.
pub(super) struct Record<A, X> {
    // Reusable controller slot, never used as a capability.
    #[cfg(feature = "levels")]
    pub(super) dynamic: core::sync::atomic::AtomicU8,
    pub(super) slot: u8,
    #[cfg_attr(feature = "levels", allow(dead_code))]
    pub(super) attributes: A,
    pub(super) extension: X,
}

pub(super) trait OnDispatch: Default {
    fn dispatched(&self);
}
impl OnDispatch for () {
    fn dispatched(&self) {}
}
#[cfg(feature = "counted")]
impl OnDispatch for core::sync::atomic::AtomicUsize {
    fn dispatched(&self) {
        self.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    }
}
#[cfg(feature = "modular")]
pub(super) struct Header {
    pub(super) key: ext_rt_api::Key,
    pub(super) extension: Extra,
}
#[cfg(feature = "modular")]
pub(super) type Metadata = Header;
#[cfg(not(feature = "modular"))]
pub(super) type Metadata = Record<Ranked, Extra>;
#[cfg(not(feature = "modular"))]
pub(super) fn task(rank: u8, slot: u8) -> Metadata {
    let attributes = contract::attributes(rank);
    Record {
        #[cfg(feature = "levels")]
        dynamic: core::sync::atomic::AtomicU8::new(attributes.0),
        slot,
        attributes,
        extension: Extra::default(),
    }
}
