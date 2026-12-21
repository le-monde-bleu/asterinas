// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_rt_api::*;
#[derive(Clone, Copy)]
pub struct Plugin {
    class: [u8; N],
    used: [u8; 2],
    phase: [u8; N],
}
impl Module for Plugin {
    const EMPTY: Self = Self {
        class: [0; N],
        used: [0; 2],
        phase: [0; N],
    };
}
impl Controller for Plugin {
    fn plan(&mut self, key: Key, rank: u8, step: Step) -> Command {
        let i = key.i();
        match (self.phase[i], step) {
            (0, Step::Prepare) => {
                let c = usize::from(rank >= 4);
                if c == 0 && self.used[0] >= 6 {
                    return Command::Deny;
                }
                self.used[c] += 1;
                self.class[i] = c as u8;
                self.phase[i] = 1;
                Command::Reserve
            }
            (1, Step::Publish) => {
                self.phase[i] = 2;
                Command::Admit
            }
            (2, Step::Block) => {
                self.phase[i] = 3;
                Command::Park
            }
            (3, Step::Wake) => {
                self.phase[i] = 2;
                Command::Resume
            }
            (1, Step::Abort) | (2, Step::Exit) => {
                self.used[self.class[i] as usize] -= 1;
                self.phase[i] = 0;
                Command::Release
            }
            _ => Command::Deny,
        }
    }
}
