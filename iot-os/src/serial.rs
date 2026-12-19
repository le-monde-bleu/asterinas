// SPDX-License-Identifier: MPL-2.0

use ostd::{
    arch::serial::{BoardSerial, UART},
    assembly::Reject,
};

#[cfg(feature = "monitor")]
const DEVICES: usize = UART | 2 | 4; // sensor and sampling timer
#[cfg(all(feature = "actuator", not(feature = "monitor")))]
const DEVICES: usize = UART | 8; // valve
#[cfg(not(any(feature = "monitor", feature = "actuator")))]
const DEVICES: usize = UART;

/// Unique board grant for the selected role, held for its entire lifetime.
pub(super) struct Port(BoardSerial<DEVICES>);

impl Port {
    pub(super) fn bind() -> Result<Self, Reject> {
        Ok(Self(BoardSerial::bind()?))
    }
    pub(super) fn read<const N: usize>(&mut self) -> [u8; N] {
        core::array::from_fn(|_| {
            loop {
                if let Some(byte) = self.0.recv() {
                    break byte;
                }
                core::hint::spin_loop();
            }
        })
    }
    pub(super) fn reply(&mut self, bytes: &[u8]) {
        self.0.send(u8::try_from(bytes.len()).unwrap());
        for &byte in bytes {
            self.0.send(byte);
        }
    }
}
