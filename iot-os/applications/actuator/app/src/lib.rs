// SPDX-License-Identifier: MPL-2.0
use iot_api::{DRY, Device, Message, WET};

pub struct Plugin {
    active: bool,
    water: u32,
}
impl Default for Plugin {
    fn default() -> Self {
        Self {
            active: false,
            water: 1,
        }
    }
}
impl Device for Plugin {
    fn handle(&mut self, e: Message) -> u16 {
        match e.kind {
            4 => {
                self.water = e.value;
                0
            }
            DRY if self.water == 0 => 8,
            DRY => {
                self.active = true;
                0
            }
            WET if core::mem::take(&mut self.active) => 7,
            WET => 0,
            _ => u16::MAX,
        }
    }
}
