// SPDX-License-Identifier: MPL-2.0
pub struct Plugin;
impl iot_api::EventHandler for Plugin {
    fn map(value: u32) -> u32 {
        value.saturating_add(4)
    }
}
impl iot_api::AdmissionPolicy for Plugin {
    fn accept(used: usize, capacity: usize) -> bool {
        used < capacity
    }
}
