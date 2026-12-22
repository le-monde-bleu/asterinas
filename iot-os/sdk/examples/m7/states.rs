// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_rt_api::*;
#[derive(Clone, Copy)]
pub struct Plugin([u8; N]);
impl Module for Plugin {
    const EMPTY: Self = Self([0; N]);
}
impl Controller for Plugin {
    fn plan(&mut self, key: Key, _: u8, s: Step) -> Command {
        let v = &mut self.0[key.i()];
        let (next, result) = match (*v, s) {
            (0, Step::Prepare) => (1, Command::Reserve),
            (1, Step::Publish) => (2, Command::Admit),
            (2, Step::Block) => (3, Command::Park),
            (3, Step::Wake) => (2, Command::Resume),
            (_, Step::Abort | Step::Exit) => (0, Command::Release),
            _ => return Command::Deny,
        };
        *v = next;
        result
    }
}
