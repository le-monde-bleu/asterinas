// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_mem_api::*;
pub struct Plugin(usize);
impl Heap for Plugin {
    const EMPTY: Self = Self(0);
    fn plan(&self, s: usize) -> Option<Target> {
        if s == 0 || s & 4095 != 0 {
            return None;
        }
        self.0.checked_add(s).map(|_| Target::Large)
    }
    fn acquired(&mut self, t: Target, s: usize, _: bool) {
        assert_eq!(self.plan(s), Some(t));
        self.0 += s;
    }
    fn release(&mut self, idx: Option<usize>, s: usize, _: usize) -> Return {
        assert!(idx.is_none() && s > 0 && s & 4095 == 0);
        self.0 = self.0.checked_sub(s).unwrap();
        Return::Large
    }
}
