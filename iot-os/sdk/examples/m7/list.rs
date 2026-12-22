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
        if self.0.iter().flatten().any(|(v, _)| v.slot == k.slot) {
            return false;
        }
        let Some(p) = self.0.iter_mut().rev().find(|p| p.is_none()) else {
            return false;
        };
        *p = Some((k, r));
        true
    }
    fn rank(&self, k: Key) -> Option<u8> {
        self.0.iter().flatten().find(|(v, _)| *v == k).map(|x| x.1)
    }
    fn change(&mut self, k: Key, r: u8) {
        self.0
            .iter_mut()
            .flatten()
            .find(|(v, _)| *v == k)
            .unwrap()
            .1 = r;
    }
    fn finish(&mut self, k: Key) {
        let i = self
            .0
            .iter()
            .position(|p| p.is_some_and(|v| v.0 == k))
            .unwrap();
        self.0[i] = None;
    }
}
