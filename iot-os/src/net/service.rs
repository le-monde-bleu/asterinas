// SPDX-License-Identifier: MPL-2.0
//! One ordered controller per boot. All multibyte fields use network order.
use iot_api::{DRY, Device, Message, WET};
use iot_apps::{Actuator, Monitor};

#[derive(Default)]
pub(super) struct Gateway {
    monitor: Monitor,
    valve: Actuator,
    last: Option<([u8; 12], [u8; 16])>,
    pub(super) applied: u32,
    pub(super) duplicates: u32,
    pub(super) rejected: u32,
}

pub(super) fn valid(data: &[u8]) -> bool {
    data.len() == 12
        && data[..3] == [b'I', b'O', 1]
        && matches!(data[3], 3 | 4)
        && data[4..8] != [0; 4]
        && value(data) <= if data[3] == 3 { 100 } else { 1 }
}
fn value(data: &[u8]) -> u32 {
    u32::from_be_bytes(data[8..12].try_into().unwrap())
}

pub(super) fn status(req: &[u8; 12], code: u8, count: u32) -> [u8; 16] {
    let mut out = [0; 16];
    out[..8].copy_from_slice(&req[..8]);
    out[8] = code;
    out[12..].copy_from_slice(&count.to_be_bytes());
    out
}

impl Gateway {
    pub(super) fn handle(&mut self, req: [u8; 12]) -> [u8; 16] {
        if let Some((previous, reply)) = self.last {
            if previous == req {
                self.duplicates = self.duplicates.saturating_add(1);
                return reply;
            }
            if req[4..8] <= previous[4..8] {
                self.rejected = self.rejected.saturating_add(1);
                return status(&req, 1, self.applied);
            }
        }
        let message = Message {
            kind: req[3].into(),
            value: value(&req),
        };
        let (event, result) = if req[3] == 3 {
            let event = self.monitor.handle(message);
            let result = match event {
                DRY | WET => self.valve.handle(Message {
                    kind: event,
                    value: 0,
                }),
                _ => 0,
            };
            (event, result)
        } else {
            (0, self.valve.handle(message))
        };
        self.applied += 1;
        let mut reply = status(&req, 0, self.applied);
        reply[9] = event as u8;
        reply[10..12].copy_from_slice(&result.to_be_bytes());
        self.last = Some((req, reply));
        reply
    }
}
