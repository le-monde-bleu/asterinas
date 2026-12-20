// SPDX-License-Identifier: MPL-2.0

#[cfg(not(target_arch = "riscv64"))]
use ostd::arch::serial::SERIAL_PORT;
#[cfg(target_arch = "riscv64")]
use ostd::{io::IoMem, mm::VmIoOnce};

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
    #[cfg(target_arch = "riscv64")]
    uart: IoMem,
    _grant: Lease<DEVICES>,
}

impl Port {
    pub(super) fn bind() -> Result<Self, Reject> {
        let grant = Lease::claim()?;
        #[cfg(not(target_arch = "riscv64"))]
        SERIAL_PORT.get().ok_or(Reject::Range)?;
        Ok(Self {
            _grant: grant,
            #[cfg(target_arch = "riscv64")]
            uart: IoMem::acquire(0x1000_0000..0x1000_0008).map_err(|_| Reject::Range)?,
        })
    }
    // QEMU virt NS16550A configured by OpenSBI. Poll only after boot.
    fn recv(&mut self) -> Option<u8> {
        #[cfg(target_arch = "riscv64")]
        {
            (self.uart.read_once::<u8>(5).unwrap() & 1 != 0)
                .then(|| self.uart.read_once(0).unwrap())
        }
        #[cfg(not(target_arch = "riscv64"))]
        SERIAL_PORT.get().unwrap().lock().recv()
    }
    #[cfg(not(feature = "udp"))]
    fn send(&mut self, byte: u8) {
        #[cfg(target_arch = "riscv64")]
        {
            while self.uart.read_once::<u8>(5).unwrap() & 0x20 == 0 {
                core::hint::spin_loop();
            }
            self.uart.write_once(0, &byte).unwrap();
        }
        #[cfg(not(target_arch = "riscv64"))]
        SERIAL_PORT.get().unwrap().lock().send(byte);
    }
    #[cfg(feature = "udp")]
    pub(super) fn stopped(&mut self) -> bool {
        self.recv() == Some(0)
    }
    #[cfg(not(feature = "udp"))]
    pub(super) fn read<const N: usize>(&mut self) -> [u8; N] {
        core::array::from_fn(|_| {
            loop {
                if let Some(byte) = self.recv() {
                    break byte;
                }
                core::hint::spin_loop();
            }
        })
    }
    #[cfg(not(feature = "udp"))]
    pub(super) fn reply(&mut self, bytes: &[u8]) {
        self.send(u8::try_from(bytes.len()).unwrap());
        for &byte in bytes {
            self.send(byte);
        }
    }
}
