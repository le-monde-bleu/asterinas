// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use core::alloc::Layout;
use ext_mem_api::{Pool, Span};
#[derive(Clone, Copy)]
pub struct Plugin(u16);
impl Pool for Plugin {
    const EMPTY: Self = Self(0);
    fn take(&mut self, l: Layout) -> Option<Span> {
        if !(1..=256).contains(&l.size()) || l.align() > 256 {
            return None;
        }
        let n = l.size().div_ceil(16);
        for i in (0..=16 - n).rev() {
            let mask = (((1u32 << n) - 1) << i) as u16;
            if self.0 & mask == 0 && (i * 16).is_multiple_of(l.align()) {
                self.0 |= mask;
                return Some(Span {
                    offset: i * 16,
                    len: n * 16,
                });
            }
        }
        None
    }
    fn give(&mut self, s: Span) -> bool {
        if s.offset >= 256 || s.len == 0 || s.len > 256 - s.offset || (s.offset | s.len) & 15 != 0 {
            return false;
        }
        let mask = (((1u32 << (s.len / 16)) - 1) << (s.offset / 16)) as u16;
        if self.0 & mask != mask {
            return false;
        }
        self.0 &= !mask;
        true
    }
    fn occupied(&self) -> u16 {
        self.0
    }
}
