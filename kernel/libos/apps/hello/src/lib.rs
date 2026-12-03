// SPDX-License-Identifier: MPL-2.0

//! A LibOS application with just the console service.

#![no_std]
#![no_main]
#![deny(unsafe_code)]

use aster_libos::{AppExitCode, console};

#[ostd::main]
fn main() {
    aster_libos::boot(app_main);
}

fn app_main() -> AppExitCode {
    match console::write(b"Hello from Asterinas LibOS!\r\n") {
        Ok(()) => AppExitCode::Success,
        Err(_) => AppExitCode::Failure,
    }
}
