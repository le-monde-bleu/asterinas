// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_rt_api::*;
#[derive(Clone, Copy)]
pub struct Plugin<Q: ReadyQueue>(Q, u8);
impl<Q: ReadyQueue> Module for Plugin<Q> {
    const EMPTY: Self = Self(Q::EMPTY, 0);
}
impl<Q: ReadyQueue> Scheduler for Plugin<Q> {
    fn event(&mut self, e: Event, j: Job, r: Option<Job>) -> bool {
        if matches!(e, Event::Change) && !r.is_some_and(|x| x.key == j.key) {
            assert!(self.0.remove(j.key).is_some());
            self.requeue(j)
        } else if matches!(e, Event::Spawn | Event::Wake) {
            self.requeue(j)
        }
        self.0.at(0).is_some() && matches!(e, Event::Yield | Event::Wait | Event::Exit)
    }
    fn at(&self, i: usize) -> Option<Job> {
        self.0.at(i)
    }
    fn take(&mut self, k: Key) -> Option<Job> {
        self.1 = 0;
        self.0.remove(k)
    }
    fn requeue(&mut self, j: Job) {
        assert!(self.0.insert(j));
    }
    fn tick(&mut self, q: u8) -> bool {
        if q == 0 || self.0.at(0).is_none() {
            return false;
        }
        self.1 = (self.1 + 1) % q;
        self.1 == 0
    }
}
