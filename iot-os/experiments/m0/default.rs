// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

#[ostd::main]
fn main() {
    ostd::early_println!("M0 ENTRY");
    ostd::early_println!("M0 PASS default");
    ostd::power::poweroff(ostd::power::ExitCode::Success);
}
