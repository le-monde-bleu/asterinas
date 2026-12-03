// SPDX-License-Identifier: MPL-2.0

//! Runtime for applications linked directly with Asterinas OS services.

#![no_std]
#![deny(unsafe_code)]
#![cfg_attr(feature = "files", feature(alloc_io))]

#[cfg(feature = "console")]
extern crate aster_uart as _;

use component::InitStage;
use ostd::{power, task::TaskOptions};

#[cfg(feature = "console")]
pub mod console;
#[cfg(feature = "files")]
pub mod files;
#[cfg(feature = "net")]
pub mod net;

pub use ostd::power::ExitCode as AppExitCode;

/// Starts a statically linked application on the boot CPU.
///
/// Call this once from `#[ostd::main]` on a single-vCPU guest. The application
/// runs in a task after its components are initialized. When it returns, the
/// runtime powers off the guest with the returned exit code.
pub fn boot(app: fn() -> AppExitCode) {
    component::init_all(InitStage::Bootstrap, component::parse_metadata!())
        .expect("failed to initialize LibOS bootstrap components");

    TaskOptions::new(move || {
        component::init_all(InitStage::Kthread, component::parse_metadata!())
            .expect("failed to initialize LibOS task components");
        power::poweroff(app());
    })
    .spawn()
    .expect("failed to start LibOS application task");
}
