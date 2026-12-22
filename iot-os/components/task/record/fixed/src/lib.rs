// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_rt_api::*;
#[derive(Clone, Copy)]
pub struct Plugin([Option<(Key, u8)>; N]);
impl Module for Plugin {
    const EMPTY: Self = Self([None; N]);
}
impl TaskRecord for Plugin {
    fn init(&mut self, k: Key, r: u8) -> bool {
        if self.0[k.i()].is_some() {
            return false;
        }
        self.0[k.i()] = Some((k, r));
        true
    }
    fn rank(&self, k: Key) -> Option<u8> {
        let (id, r) = self.0[k.i()]?;
        (id == k).then_some(r)
    }
    fn change(&mut self, k: Key, r: u8) {
        self.0[k.i()] = Some((k, r));
    }
    fn finish(&mut self, k: Key) {
        self.0[k.i()] = None;
    }
}
