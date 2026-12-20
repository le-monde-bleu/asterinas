// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]

//! Irrigation state machines and the fixed Gateway protocol profile.
use iot_api::{DRY, Device, Frame, Message, Payload, WET};

#[derive(Default)]
pub struct Monitor {
    active: bool,
}
impl Device for Monitor {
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

pub struct Actuator {
    active: bool,
    water: u32,
}
impl Default for Actuator {
    fn default() -> Self {
        Self {
            active: false,
            water: 1,
        }
    }
}
impl Device for Actuator {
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

const REQUEST: &[u8] = b"\x05\x02WF\x39localhost\x42\x27\x66\x49/moisture\xff";
const HEADER: &[u8] = b"POST /moisture HTTP/1.1\r\nHost: localhost:10086\r\n\r\n";

pub fn parse(frame: &Frame) -> Option<Payload> {
    frame.strip_prefix(REQUEST).and_then(|p| p.try_into().ok())
}
pub fn response(bytes: Payload) -> [u8; HEADER.len() + 4] {
    let mut out = [0; HEADER.len() + 4];
    out[..HEADER.len()].copy_from_slice(HEADER);
    out[HEADER.len()..].copy_from_slice(&bytes);
    out
}

#[derive(Default)]
pub struct Echo;
impl iot_api::EventApplication for Echo {
    fn init(&mut self, _: &mut dyn iot_api::EventContext) {}
    fn handle(&mut self, value: u32, context: &mut dyn iot_api::EventContext) {
        if let Ok(result) = context.service(value) {
            let _ = context.publish(result);
        }
    }
}
impl iot_api::ThreadApplication for Echo {
    fn run(context: &mut dyn iot_api::ThreadContext) {
        if let Ok(result) = context.service(context.task_label()) {
            let _ = context.publish(result);
        }
    }
}
