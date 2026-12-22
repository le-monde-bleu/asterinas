// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_rt_api::*;
#[derive(Clone, Copy)]
pub struct Plugin([Option<Job>; N]);
impl Module for Plugin {
    const EMPTY: Self = Self([None; N]);
}
impl ReadyQueue for Plugin {
    fn at(&self, i: usize) -> Option<Job> {
        self.0.get(i).copied().flatten()
    }
    fn insert(&mut self, j: Job) -> bool {
        if self.0.iter().flatten().any(|x| x.key.slot == j.key.slot) {
            return false;
        }
        if let Some(p) = self.0.iter_mut().find(|v| v.is_none()) {
            *p = Some(j);
            true
        } else {
            false
        }
    }
    fn remove(&mut self, k: Key) -> Option<Job> {
        let n = self.0.iter().position(|v| v.is_some_and(|x| x.key == k))?;
        let old = self.0[n];
        self.0.copy_within(n + 1.., n);
        self.0[N - 1] = None;
        old
    }
}
