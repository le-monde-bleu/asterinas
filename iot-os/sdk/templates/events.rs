// SPDX-License-Identifier: MPL-2.0
use iot_api::{AdmissionPolicy, EventHandler};

pub struct Plugin;
impl EventHandler for Plugin {
    fn map(input: u32) -> u32 {
        input + 1
    }
}
impl AdmissionPolicy for Plugin {
    fn accept(used: usize, capacity: usize) -> bool {
        used < capacity
    }
}
