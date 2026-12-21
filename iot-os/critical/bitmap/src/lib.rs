// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_rt_api::*;
#[derive(Clone, Copy)]
pub struct Plugin {
    levels: [u8; 8],
    a: [Option<Job>; N],
}
impl Module for Plugin {
    const EMPTY: Self = Self {
        levels: [0; 8],
        a: [None; N],
    };
}
impl ReadyQueue for Plugin {
    fn insert(&mut self, j: Job) -> bool {
        let i = j.key.i();
        if self.a[i].is_some() {
            return false;
        }
        self.a[i] = Some(j);
        self.levels[j.rank.min(7) as usize] |= 1 << i;
        true
    }
    fn remove(&mut self, k: Key) -> Option<Job> {
        let j = self.a[k.i()]?;
        if j.key != k {
            return None;
        }
        self.levels[j.rank.min(7) as usize] &= !(1 << k.i());
        self.a[k.i()].take()
    }
    fn at(&self, mut index: usize) -> Option<Job> {
        for &level in self.levels.iter().rev() {
            let mut bits = level;
            if index >= bits.count_ones() as usize {
                index -= bits.count_ones() as usize;
                continue;
            }
            loop {
                let i = (0..N)
                    .filter(|i| bits & (1 << i) != 0)
                    .min_by_key(|&i| self.a[i].unwrap().sequence)?;
                if index == 0 {
                    return self.a[i];
                }
                index -= 1;
                bits &= !(1 << i);
            }
        }
        None
    }
}
