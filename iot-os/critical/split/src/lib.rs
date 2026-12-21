// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_rt_api::*;
#[derive(Clone, Copy)]
pub struct Plugin {
    keys: [Option<Key>; N],
    rank: [u8; N],
    index: [u8; N],
}
impl Module for Plugin {
    const EMPTY: Self = Self {
        keys: [None; N],
        rank: [0; N],
        index: [0; N],
    };
}
impl TaskRecord for Plugin {
    fn init(&mut self, k: Key, r: u8) -> bool {
        let Some(i) = self.keys.iter().rposition(Option::is_none) else {
            return false;
        };
        self.index[k.i()] = i as u8;
        self.keys[i] = Some(k);
        self.rank[i] = r;
        true
    }
    fn rank(&self, k: Key) -> Option<u8> {
        let i = self.index[k.i()] as usize;
        (self.keys[i] == Some(k)).then_some(self.rank[i])
    }
    fn change(&mut self, k: Key, r: u8) {
        self.rank[self.index[k.i()] as usize] = r;
    }
    fn finish(&mut self, k: Key) {
        let i = self.index[k.i()] as usize;
        self.keys[i] = None;
        self.rank[i] = 0;
    }
}
