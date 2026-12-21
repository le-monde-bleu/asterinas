// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_rt_api::*;
#[derive(Clone, Copy)]
pub struct Plugin<Q: ReadyQueue> {
    queue: Q,
    ticks: u8,
}
impl<Q: ReadyQueue> Module for Plugin<Q> {
    const EMPTY: Self = Self {
        queue: Q::EMPTY,
        ticks: 0,
    };
}
impl<Q: ReadyQueue> Scheduler for Plugin<Q> {
    fn event(&mut self, e: Event, j: Job, running: Option<Job>) -> bool {
        match e {
            Event::Spawn | Event::Wake => {
                assert!(self.queue.insert(j));
            }
            Event::Change if Some(j.key) != running.map(|x| x.key) => {
                self.queue.remove(j.key).unwrap();
                assert!(self.queue.insert(j));
            }
            _ => {}
        }
        matches!(e, Event::Wait | Event::Exit | Event::Yield) && self.at(0).is_some()
    }
    fn at(&self, i: usize) -> Option<Job> {
        self.queue.at(i)
    }
    fn take(&mut self, k: Key) -> Option<Job> {
        self.ticks = 0;
        self.queue.remove(k)
    }
    fn requeue(&mut self, j: Job) {
        assert!(self.queue.insert(j))
    }
    fn tick(&mut self, q: u8) -> bool {
        if q == 0 || self.at(0).is_none() {
            return false;
        }
        self.ticks += 1;
        if self.ticks < q {
            return false;
        }
        self.ticks = 0;
        true
    }
}
