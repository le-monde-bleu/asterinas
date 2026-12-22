// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_mem_api::*;
/// Per-class partial-page lists encoded as bitsets. Full pages remain owned.
pub struct Plugin {
    vacant: [u64; 4],
    partial: [[u64; 4]; 8],
}
fn first(set: &[u64; 4]) -> Option<usize> {
    set.iter()
        .enumerate()
        .find(|(_, w)| **w != 0)
        .map(|(i, w)| i * 64 + w.trailing_zeros() as usize)
}
fn class(size: usize) -> usize {
    size.ilog2() as usize - 4
}
impl Heap for Plugin {
    const EMPTY: Self = Self {
        vacant: [u64::MAX; 4],
        partial: [[0; 4]; 8],
    };
    fn plan(&self, size: usize) -> Option<Target> {
        if size >= 4096 {
            return Some(Target::Large);
        }
        first(&self.partial[class(size)])
            .map(Target::Reuse)
            .or_else(|| first(&self.vacant).map(Target::New))
    }
    fn acquired(&mut self, t: Target, size: usize, full: bool) {
        let i = match t {
            Target::Large => return,
            Target::New(i) | Target::Reuse(i) => i,
        };
        let bit = 1u64 << (i % 64);
        self.vacant[i / 64] &= !bit;
        let set = &mut self.partial[class(size)][i / 64];
        if full {
            *set &= !bit
        } else {
            *set |= bit
        }
    }
    fn release(&mut self, i: Option<usize>, size: usize, left: usize) -> Return {
        let Some(i) = i else { return Return::Large };
        let bit = 1u64 << (i % 64);
        let set = &mut self.partial[class(size)][i / 64];
        if left == 0 {
            *set &= !bit;
            self.vacant[i / 64] |= bit;
            Return::Drop
        } else {
            *set |= bit;
            Return::Keep
        }
    }
}
