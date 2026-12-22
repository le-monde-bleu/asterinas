// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_mem_api::*;
#[derive(Clone, Copy)]
pub struct Plugin([bool; 16]);
impl Pool for Plugin {
    const EMPTY: Self = Self([false; 16]);
    fn take(&mut self, l: core::alloc::Layout) -> Option<Span> {
        if l.size() == 0 || l.size() > 256 || l.align() > 256 {
            return None;
        }
        let n = l.size().div_ceil(16);
        let i = self
            .0
            .windows(n)
            .enumerate()
            .rev()
            .find(|(i, a)| (i * 16).is_multiple_of(l.align()) && !a.contains(&true))?
            .0;
        self.0[i..i + n].fill(true);
        Some(Span {
            offset: i * 16,
            len: n * 16,
        })
    }
    fn give(&mut self, s: Span) -> bool {
        if s.offset >= 256 || s.len == 0 || s.len > 256 - s.offset || (s.offset | s.len) & 15 != 0 {
            return false;
        }
        let v = &mut self.0[s.offset / 16..(s.offset + s.len) / 16];
        if v.contains(&false) {
            return false;
        }
        v.fill(false);
        true
    }
    fn occupied(&self) -> u16 {
        self.0.iter().rev().fold(0, |x, v| (x << 1) | u16::from(*v))
    }
}
