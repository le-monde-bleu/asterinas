// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_mem_api::*;
pub struct Plugin {
    pages: usize,
}
impl Heap for Plugin {
    const EMPTY: Self = Self { pages: 0 };
    fn plan(&self, size: usize) -> Option<Target> {
        (size != 0 && size.is_multiple_of(4096) && self.pages.checked_add(size / 4096).is_some())
            .then_some(Target::Large)
    }
    fn acquired(&mut self, t: Target, size: usize, _: bool) {
        assert_eq!(t, Target::Large);
        self.pages += size / 4096
    }
    fn release(&mut self, i: Option<usize>, size: usize, _: usize) -> Return {
        assert!(i.is_none());
        self.pages = self.pages.checked_sub(size / 4096).unwrap();
        Return::Large
    }
}
