// SPDX-License-Identifier: MPL-2.0
use iot_api::{DRY, Device, Message, WET};

#[derive(Default)]
pub struct Plugin {
    active: bool,
}
impl Device for Plugin {
    fn handle(&mut self, e: Message) -> u16 {
        match e.kind {
            3 if !self.active && e.value < 30 => {
                self.active = true;
                DRY
            }
            3 if self.active && e.value > 50 => {
                self.active = false;
                WET
            }
            3 => 0,
            _ => u16::MAX,
        }
    }
}
