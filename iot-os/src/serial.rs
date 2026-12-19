// SPDX-License-Identifier: MPL-2.0

use ostd::arch::serial::SERIAL_PORT;

use crate::assembly::{Lease, Reject};

const UART: usize = 1;

#[cfg(feature = "monitor")]
const DEVICES: usize = UART | 2 | 4; // sensor and sampling timer
#[cfg(all(feature = "actuator", not(feature = "monitor")))]
const DEVICES: usize = UART | 8; // valve
#[cfg(not(any(feature = "monitor", feature = "actuator")))]
const DEVICES: usize = UART;

/// Unique board grant for the selected role, held for its entire lifetime.
pub(super) struct Port {
    _grant: Lease<DEVICES>,
}

impl Port {
    pub(super) fn bind() -> Result<Self, Reject> {
        SERIAL_PORT.get().ok_or(Reject::Range)?;
        Ok(Self {
            _grant: Lease::claim()?,
        })
    }
    #[cfg(feature = "udp")]
    pub(super) fn stopped(&mut self) -> bool {
        SERIAL_PORT.get().unwrap().lock().recv() == Some(0)
    }
    #[cfg(not(feature = "udp"))]
    pub(super) fn read<const N: usize>(&mut self) -> [u8; N] {
        core::array::from_fn(|_| {
            loop {
                if let Some(byte) = SERIAL_PORT.get().unwrap().lock().recv() {
                    break byte;
                }
                core::hint::spin_loop();
            }
        })
    }
    #[cfg(not(feature = "udp"))]
    pub(super) fn reply(&mut self, bytes: &[u8]) {
        SERIAL_PORT
            .get()
            .unwrap()
            .lock()
            .send(u8::try_from(bytes.len()).unwrap());
        for &byte in bytes {
            SERIAL_PORT.get().unwrap().lock().send(byte);
        }
    }
}
