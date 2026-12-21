// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_rt_api::*;
#[derive(Clone, Copy)]
pub struct Plugin {
    reserved: u8,
    sleep: u8,
}
impl Module for Plugin {
    const EMPTY: Self = Self {
        reserved: 0,
        sleep: 0,
    };
}
impl Controller for Plugin {
    fn plan(&mut self, key: Key, _: u8, step: Step) -> Command {
        let bit = 1 << key.slot;
        match step {
            Step::Prepare if self.reserved & bit == 0 => {
                self.reserved |= bit;
                Command::Reserve
            }
            Step::Publish if self.reserved & bit != 0 => Command::Admit,
            Step::Block => {
                self.sleep |= bit;
                Command::Park
            }
            Step::Wake if self.sleep & bit != 0 => {
                self.sleep &= !bit;
                Command::Resume
            }
            Step::Exit | Step::Abort => {
                self.reserved &= !bit;
                self.sleep &= !bit;
                Command::Release
            }
            _ => Command::Deny,
        }
    }
}
