// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_rt_api::*;
#[derive(Clone, Copy)]
pub struct Plugin {
    heap: [Option<Job>; N],
    n: usize,
    elapsed: u8,
}
impl Module for Plugin {
    const EMPTY: Self = Self {
        heap: [None; N],
        n: 0,
        elapsed: 0,
    };
}
fn earlier(a: Job, b: Job) -> bool {
    if a.due == b.due {
        a.sequence < b.sequence
    } else {
        (a.due.wrapping_sub(b.due) as i64) < 0
    }
}
impl Plugin {
    fn up(&mut self, mut i: usize) {
        while i > 0 {
            let p = (i - 1) / 2;
            if !earlier(self.heap[i].unwrap(), self.heap[p].unwrap()) {
                break;
            }
            self.heap.swap(i, p);
            i = p;
        }
    }
    fn push(&mut self, j: Job) {
        self.heap[self.n] = Some(j);
        self.n += 1;
        self.up(self.n - 1)
    }
    fn remove(&mut self, k: Key) -> Option<Job> {
        let mut i = (0..self.n).find(|&i| self.heap[i].unwrap().key == k)?;
        self.n -= 1;
        self.heap.swap(i, self.n);
        let old = self.heap[self.n].take();
        if i == self.n {
            return old;
        }
        if i > 0 && earlier(self.heap[i].unwrap(), self.heap[(i - 1) / 2].unwrap()) {
            self.up(i);
            return old;
        }
        while 2 * i + 1 < self.n {
            let mut c = 2 * i + 1;
            if c + 1 < self.n && earlier(self.heap[c + 1].unwrap(), self.heap[c].unwrap()) {
                c += 1
            }
            if !earlier(self.heap[c].unwrap(), self.heap[i].unwrap()) {
                break;
            }
            self.heap.swap(i, c);
            i = c;
        }
        old
    }
}
impl Scheduler for Plugin {
    fn event(&mut self, e: Event, j: Job, r: Option<Job>) -> bool {
        match e {
            Event::Spawn | Event::Wake => {
                self.push(j);
                return r.is_some_and(|cur| earlier(j, cur));
            }
            Event::Change if Some(j.key) != r.map(|x| x.key) => {
                self.remove(j.key).unwrap();
                self.push(j)
            }
            _ => {}
        }
        self.n != 0 && matches!(e, Event::Wait | Event::Exit | Event::Yield)
    }
    fn at(&self, i: usize) -> Option<Job> {
        if i == 0 {
            return self.heap[0];
        }
        let mut copy = *self;
        for _ in 0..i {
            copy.remove(copy.heap[0]?.key)?;
        }
        copy.heap[0]
    }
    fn take(&mut self, k: Key) -> Option<Job> {
        self.elapsed = 0;
        self.remove(k)
    }
    fn requeue(&mut self, j: Job) {
        self.push(j)
    }
    fn tick(&mut self, q: u8) -> bool {
        if self.n == 0 || q == 0 {
            return false;
        }
        self.elapsed = (self.elapsed + 1) % q;
        self.elapsed == 0
    }
}
