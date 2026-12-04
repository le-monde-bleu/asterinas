// SPDX-License-Identifier: MPL-2.0

//! Exercises a VirtIO block device from a native LibOS application.

#![no_std]
#![no_main]
#![deny(unsafe_code)]

use aster_libos::{AppExitCode, block, console};
use ostd::{Error, boot::boot_info, mm::VmIo};

const PAYLOAD: [u8; block::SECTOR_SIZE] = [0x5a; block::SECTOR_SIZE];

#[ostd::main]
fn main() {
    aster_libos::boot(app_main);
}

fn app_main() -> AppExitCode {
    let Some(device) = block::lookup_by_name("vda") else {
        let _ = console::write(b"storage: vda missing\r\n");
        return AppExitCode::Failure;
    };
    let cmdline = &boot_info().kernel_cmdline;
    let mode = cmdline
        .split_ascii_whitespace()
        .take_while(|argument| *argument != "--")
        .find_map(|argument| argument.strip_prefix("libos.storage="));
    match exercise(device.as_ref(), mode) {
        Ok(message) => {
            let _ = console::write(message);
            AppExitCode::Success
        }
        Err(message) => {
            let _ = console::write(message);
            AppExitCode::Failure
        }
    }
}

fn exercise(
    device: &dyn block::BlockDevice,
    mode: Option<&str>,
) -> Result<&'static [u8], &'static [u8]> {
    let mut initial = [0; block::SECTOR_SIZE];
    device
        .read_bytes(0, &mut initial)
        .map_err(|_| b"storage: read failed\r\n".as_slice())?;

    match mode {
        None => Ok(b"storage: vda ready, sector read complete\r\n"),
        Some("verify") if initial == PAYLOAD => Ok(b"storage: reboot readback passed\r\n"),
        Some("verify") => Err(b"storage: persisted data mismatch\r\n"),
        Some("write") => write_and_sync(device),
        Some("reject-write") => check_write_rejected(device, &initial),
        Some(_) => Err(b"storage: unknown mode\r\n"),
    }
}

fn write_and_sync(device: &dyn block::BlockDevice) -> Result<&'static [u8], &'static [u8]> {
    let end = device
        .metadata()
        .nr_sectors
        .checked_mul(block::SECTOR_SIZE)
        .ok_or(b"storage: capacity overflow\r\n".as_slice())?;
    if !matches!(device.write_bytes(end, &PAYLOAD), Err(Error::InvalidArgs)) {
        return Err(b"storage: out-of-range write was not rejected\r\n");
    }
    device
        .write_bytes(0, &PAYLOAD)
        .map_err(|_| b"storage: write failed\r\n".as_slice())?;
    if !matches!(device.sync(), Ok(block::BioStatus::Complete)) {
        return Err(b"storage: flush failed\r\n");
    }
    Ok(b"storage: write, flush and bounds checks passed\r\n")
}

fn check_write_rejected(
    device: &dyn block::BlockDevice,
    initial: &[u8; block::SECTOR_SIZE],
) -> Result<&'static [u8], &'static [u8]> {
    if !matches!(device.write_bytes(0, &PAYLOAD), Err(Error::IoError)) {
        return Err(b"storage: expected an I/O error from the read-only device\r\n");
    }
    let mut actual = [0; block::SECTOR_SIZE];
    device
        .read_bytes(0, &mut actual)
        .map_err(|_| b"storage: read after rejection failed\r\n".as_slice())?;
    if actual != *initial {
        return Err(b"storage: bytes changed after rejected write\r\n");
    }
    Ok(b"storage: read-only device rejected write\r\n")
}
