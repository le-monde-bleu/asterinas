// SPDX-License-Identifier: MPL-2.0

//! Access to the UART console from a running LibOS application.

/// Indicates that the guest did not register a UART console.
#[derive(Debug)]
pub struct ConsoleUnavailable;

/// Writes bytes to the guest's UART console.
pub fn write(bytes: &[u8]) -> Result<(), ConsoleUnavailable> {
    let device = aster_console::all_devices_lock()
        .get(aster_console::UART_CONSOLE_NAME)
        .cloned()
        .ok_or(ConsoleUnavailable)?;
    device.send(bytes);
    Ok(())
}
