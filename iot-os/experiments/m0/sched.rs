// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]

// Real order lives here. Handles and CPU assignment stay in the adapter.
pub struct Ready {
    ids: [usize; 8],
    n: usize,
    pub wakes: usize,
    pub requests: usize,
}
impl Ready {
    pub const fn new() -> Self {
        Self {
            ids: [0; 8],
            n: 0,
            wakes: 0,
            requests: 0,
        }
    }
    pub fn enqueue(&mut self, id: usize, wake: bool) -> bool {
        // New arrivals before older work. Rotated tasks go to the tail.
        self.ids.copy_within(0..self.n, 1);
        self.ids[0] = id;
        self.n += 1;
        self.wakes += usize::from(wake);
        wake
    }
    pub fn update(&mut self, tick: bool) -> bool {
        if tick && self.n != 0 {
            self.requests += 1;
        }
        self.n != 0
    }
    pub fn pick(&mut self, previous: Option<usize>) -> Option<usize> {
        if self.n == 0 {
            return None;
        }
        let next = self.ids[0];
        self.ids.copy_within(1..self.n, 0);
        self.n -= 1;
        if let Some(id) = previous {
            self.ids[self.n] = id;
            self.n += 1;
        }
        Some(next)
    }
}
