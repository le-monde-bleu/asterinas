// SPDX-License-Identifier: MPL-2.0

//! Exercises a VirtIO block device from a native LibOS application.

#![no_std]
#![no_main]
#![deny(unsafe_code)]

use aster_libos::{AppExitCode, block, console};
use ostd::mm::VmIo;

#[ostd::main]
fn main() {
    aster_libos::boot(app_main);
}

fn app_main() -> AppExitCode {
    let Some(device) = block::lookup_by_name("vda") else {
        let _ = console::write(b"storage: vda missing\r\n");
        return AppExitCode::Failure;
    };
    let mut sector = [0; block::SECTOR_SIZE];
    if device.read_bytes(0, &mut sector).is_err() {
        let _ = console::write(b"storage: read failed\r\n");
        return AppExitCode::Failure;
    }
    let _ = console::write(b"storage: vda ready, sector read complete\r\n");
    AppExitCode::Success
}
