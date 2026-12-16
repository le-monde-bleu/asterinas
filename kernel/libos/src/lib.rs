// SPDX-License-Identifier: MPL-2.0

//! Runtime for applications linked directly with Asterinas OS services.

#![no_std]
#![deny(unsafe_code)]

#[cfg(any(feature = "console", feature = "virtiofs"))]
extern crate alloc;
#[cfg(feature = "console")]
extern crate aster_uart as _;

use component::{ComponentSystemInitError, InitStage};
use ostd::{power, task::TaskOptions};
#[cfg(feature = "block")]
pub mod block;
#[cfg(feature = "ext2")]
pub use aster_ext2 as ext2;

#[cfg(feature = "console")]
pub mod console;
pub mod files;
#[cfg(feature = "net")]
pub mod net;
#[cfg(feature = "readiness")]
pub mod readiness;
pub mod time;

pub use ostd::power::ExitCode as AppExitCode;

/// Starts a statically linked application on the boot CPU.
///
/// Call this once from `#[ostd::main]` on a single-vCPU guest. The application
/// runs in a task after its components are initialized. When it returns, the
/// runtime powers off the guest with the returned exit code.
pub fn boot(app: fn() -> AppExitCode) {
    time::init();
    #[cfg(feature = "console")]
    let mut trace = component_trace_requested(&ostd::boot::boot_info().kernel_cmdline)
        .then(alloc::vec::Vec::new);

    init_stage(
        InitStage::Bootstrap,
        #[cfg(feature = "console")]
        &mut trace,
    )
    .expect("failed to initialize LibOS bootstrap components");

    TaskOptions::new(move || {
        init_stage(
            InitStage::Kthread,
            #[cfg(feature = "console")]
            &mut trace,
        )
        .expect("failed to initialize LibOS task components");
        #[cfg(feature = "block")]
        block::start_workers().expect("failed to start LibOS block request workers");
        #[cfg(feature = "console")]
        if let Some(trace) = trace {
            for line in trace {
                let _ = console::write(line.as_bytes());
            }
        }
        power::poweroff(app());
    })
    .spawn()
    .expect("failed to start LibOS application task");
}

fn init_stage(
    stage: InitStage,
    #[cfg(feature = "console")] trace: &mut Option<alloc::vec::Vec<alloc::string::String>>,
) -> Result<(), ComponentSystemInitError> {
    let components = component::parse_metadata!();
    #[cfg(feature = "console")]
    if let Some(trace) = trace {
        let stage_name = alloc::format!("{stage:?}");
        component::init_all_observed(stage, components, |name, result| {
            let outcome = if result.is_ok() { "ok" } else { "error" };
            trace.push(alloc::format!(
                "LibOS component {stage_name} {name} {outcome}\r\n"
            ));
        })?;
        trace.push(alloc::format!(
            "LibOS component stage {stage_name} complete\r\n"
        ));
        return Ok(());
    }

    component::init_all(stage, components)
}

#[cfg(feature = "console")]
fn component_trace_requested(command_line: &str) -> bool {
    let mut in_quotes = false;
    command_line
        .split(|c: char| {
            if c == '"' {
                in_quotes = !in_quotes;
            }
            c.is_ascii_whitespace() && !in_quotes
        })
        .map(|token| match token.strip_prefix('"') {
            Some(quoted) => quoted.strip_suffix('"').unwrap_or(quoted),
            None => token,
        })
        .take_while(|argument| *argument != "--")
        .any(|argument| argument == "libos.component_trace")
}
