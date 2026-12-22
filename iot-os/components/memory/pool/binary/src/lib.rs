// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use core::alloc::Layout;
use ext_mem_api::{Pool, Span};
/// Per-order bitmap of free buddies, from 16 to 256 bytes.
#[derive(Clone, Copy)]
pub struct Plugin([u16; 5]);
impl Pool for Plugin {
    const EMPTY: Self = Self([0, 0, 0, 0, 1]);
    fn take(&mut self, l: Layout) -> Option<Span> {
        if !(1..=256).contains(&l.size()) || l.align() > 256 {
            return None;
        }
        let len = l.size().max(l.align()).max(16).next_power_of_two();
        let order = len.ilog2() as usize - 4;
        let top = (order..5).find(|&i| self.0[i] != 0)?;
        let mut i = self.0[top].trailing_zeros() as usize;
        self.0[top] &= !(1 << i);
        for k in (order..top).rev() {
            i *= 2;
            self.0[k] |= 1 << (i + 1)
        }
        Some(Span {
            offset: i * len,
            len,
        })
    }
    fn give(&mut self, s: Span) -> bool {
        if !(16..=256).contains(&s.len)
            || !s.len.is_power_of_two()
            || s.offset >= 256
            || !s.offset.is_multiple_of(s.len)
        {
            return false;
        }
        let mask = (((1u32 << (s.len / 16)) - 1) << (s.offset / 16)) as u16;
        if self.occupied() & mask != mask {
            return false;
        }
        let mut i = s.offset / s.len;
        for k in s.len.ilog2() as usize - 4..5 {
            let partner = 1 << (i ^ 1);
            if self.0[k] & partner == 0 {
                self.0[k] |= 1 << i;
                return true;
            }
            self.0[k] &= !partner;
            i /= 2;
        }
        false
    }
    fn occupied(&self) -> u16 {
        let mut free = 0u16;
        for k in 0..5 {
            for i in 0..(16 >> k) {
                if self.0[k] & (1 << i) != 0 {
                    free |= (((1u32 << (1 << k)) - 1) << (i << k)) as u16;
                }
            }
        }
        !free
    }
}
