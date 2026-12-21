// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_rt_api::*;
#[derive(Clone, Copy)]
pub struct Plugin {
    a: [Option<Job>; N],
    head: usize,
    n: usize,
}
impl Module for Plugin {
    const EMPTY: Self = Self {
        a: [None; N],
        head: 0,
        n: 0,
    };
}
impl ReadyQueue for Plugin {
    fn insert(&mut self, j: Job) -> bool {
        if self.n == N || self.a.iter().flatten().any(|x| x.key.slot == j.key.slot) {
            return false;
        }
        self.a[(self.head + self.n) % N] = Some(j);
        self.n += 1;
        true
    }
    fn remove(&mut self, k: Key) -> Option<Job> {
        let i = (0..self.n).find(|&i| self.at(i).unwrap().key == k)?;
        let old = self.at(i);
        for a in (1..=i).rev() {
            self.a[(self.head + a) % N] = self.at(a - 1);
        }
        self.a[self.head] = None;
        self.head = (self.head + 1) % N;
        self.n -= 1;
        old
    }
    fn at(&self, i: usize) -> Option<Job> {
        if i < self.n {
            self.a[(self.head + i) % N]
        } else {
            None
        }
    }
}
