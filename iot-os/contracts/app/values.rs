// SPDX-License-Identifier: MPL-2.0
pub const DRY: u16 = 5;
pub const WET: u16 = 6;

#[derive(Clone, Copy)]
pub struct Message {
    pub kind: u16,
    pub value: u32,
}

pub trait Device {
    fn handle(&mut self, message: Message) -> u16;
}

pub type Frame = [u8; 32];
pub type Payload = [u8; 4];

