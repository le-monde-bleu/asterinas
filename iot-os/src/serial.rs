// SPDX-License-Identifier: MPL-2.0

use ostd::arch::serial::SERIAL_PORT;

pub(super) fn read<const N: usize>() -> [u8; N] {
    let uart = SERIAL_PORT.get().unwrap();
    core::array::from_fn(|_| {
        loop {
            if let Some(byte) = uart.lock().recv() {
                break byte;
            }
            core::hint::spin_loop();
        }
    })
}

pub(super) fn reply(bytes: &[u8]) {
    let uart = SERIAL_PORT.get().unwrap();
    uart.lock().send(u8::try_from(bytes.len()).unwrap());
    for &byte in bytes {
        uart.lock().send(byte);
    }
}
