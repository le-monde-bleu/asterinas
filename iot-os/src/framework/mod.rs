// SPDX-License-Identifier: MPL-2.0
//! Ordinary callbacks receive values, never a platform handle or lock guard.
use iot_api::{Denied, EventHandler, Select};

pub(super) fn select<S: Select<u8>>(ranks: &[u8]) -> Option<usize> {
    S::pick(ranks).filter(|&i| i < ranks.len())
}

pub(super) fn map<M: EventHandler>(value: u32) -> u32 {
    M::map(value)
}

/// Only the composition root grants access. Observations cannot grant it.
pub(super) struct Sensor(Option<u32>);

impl Sensor {
    pub(super) fn new(enabled: bool) -> Self {
        Self(enabled.then_some(10))
    }

    pub(super) fn observe(&mut self, value: u32) {
        if let Some(reading) = &mut self.0 {
            *reading = value;
        }
    }

    pub(super) fn sample(&self) -> Result<u32, Denied> {
        self.0.ok_or(Denied)
    }
}

/// Statically selected conversion of the trusted input stream.
pub(crate) trait SampleSource {
    fn read(value: u32) -> u32;
}

pub(crate) struct Simulated;
impl SampleSource for Simulated {
    fn read(value: u32) -> u32 {
        value
    }
}

pub(crate) struct Offset;
impl SampleSource for Offset {
    fn read(value: u32) -> u32 {
        value.saturating_add(10)
    }
}
