// SPDX-License-Identifier: MPL-2.0
use core::sync::atomic::{AtomicU32, Ordering::SeqCst};
use iot_api::DatagramWorker;

pub struct Plugin;
static LAST: [AtomicU32; 3] = [const { AtomicU32::new(0) }; 3];

impl DatagramWorker for Plugin {
    fn process(_lane: u8, message: [u8; 12]) -> (u8, u32) {
        let device = usize::from(message[2]);
        let seq = u32::from_be_bytes(message[4..8].try_into().unwrap());
        let reading = u32::from_be_bytes(message[8..].try_into().unwrap());
        let Some(last) = LAST.get(device) else {
            return (5, 0);
        };
        if message[..2] != *b"GW" || message[3] != 1 || reading > 100 || seq == 0 {
            return (5, 0);
        }
        match last.fetch_max(seq, SeqCst).cmp(&seq) {
            core::cmp::Ordering::Equal => (3, 0),
            core::cmp::Ordering::Greater => (4, 0),
            core::cmp::Ordering::Less => (u8::from(reading >= 80), reading),
        }
    }
}
