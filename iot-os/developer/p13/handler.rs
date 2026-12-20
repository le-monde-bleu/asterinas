// SPDX-License-Identifier: MPL-2.0
pub struct Plugin;
impl iot_api::EventHandler for Plugin {
    fn map(v: u32) -> u32 {
        v.saturating_add(4)
    }
}
