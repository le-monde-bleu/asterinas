// SPDX-License-Identifier: MPL-2.0

//! Trusted, bounded ticket storage. The owner serializes operations under
//! the runqueue lock. Backends cannot access task handles or issue tickets.
use super::{Ready, Ticket};

/// Both backends preserve admission order when removing an arbitrary ticket.
/// The task table guarantees one spare slot before push, including requeue.
pub(crate) trait QueueStore<const N: usize> {
    const EMPTY: Self;
    fn snapshot(&self) -> Ready<N>;
    fn push(&mut self, id: Ticket);
    /// Missing tickets must leave all state unchanged.
    fn remove(&mut self, id: Ticket) -> bool;
    /// Only called after membership and capacity validation.
    fn replace(&mut self, order: &[Ticket])
    where
        Self: Sized,
    {
        let mut new = Self::EMPTY;
        for &id in order {
            new.push(id);
        }
        *self = new;
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Packed<const N: usize>(Ready<N>);
impl<const N: usize> QueueStore<N> for Packed<N> {
    const EMPTY: Self = Self(Ready::EMPTY);
    fn snapshot(&self) -> Ready<N> {
        self.0
    }
    fn push(&mut self, id: Ticket) {
        self.0.push(id)
    }
    fn remove(&mut self, id: Ticket) -> bool {
        let q = &mut self.0;
        let Some(pos) = q.items().iter().position(|&t| t == id) else {
            return false;
        };
        q.items.copy_within(pos + 1..q.len, pos);
        q.len -= 1;
        q.items[q.len] = Ticket(0);
        true
    }
}

#[cfg(any(feature = "ring", test))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Ring<const N: usize> {
    slots: [Ticket; N],
    head: usize,
    len: usize,
}

#[cfg(any(feature = "ring", test))]
impl<const N: usize> Ring<N> {
    // Only called for an occupied position or a proven free tail slot.
    fn index(&self, i: usize) -> usize {
        (self.head + i) % N
    }
}

#[cfg(any(feature = "ring", test))]
impl<const N: usize> QueueStore<N> for Ring<N> {
    const EMPTY: Self = Self {
        slots: [Ticket(0); N],
        head: 0,
        len: 0,
    };
    fn snapshot(&self) -> Ready<N> {
        let mut view = Ready::EMPTY;
        for i in 0..self.len {
            view.push(self.slots[self.index(i)]);
        }
        view
    }
    fn push(&mut self, id: Ticket) {
        assert!(self.len < N);
        let tail = self.index(self.len);
        self.slots[tail] = id;
        self.len += 1;
    }
    fn remove(&mut self, id: Ticket) -> bool {
        let Some(pos) = (0..self.len).find(|&i| self.slots[self.index(i)] == id) else {
            return false;
        };
        // Shift the shorter side. Removing the head or tail moves no tickets.
        if pos < self.len / 2 {
            for i in (1..=pos).rev() {
                let dst = self.index(i);
                self.slots[dst] = self.slots[self.index(i - 1)];
            }
            self.slots[self.head] = Ticket(0);
            self.head = self.index(1);
        } else {
            for i in pos..self.len - 1 {
                let dst = self.index(i);
                self.slots[dst] = self.slots[self.index(i + 1)];
            }
            let last = self.index(self.len - 1);
            self.slots[last] = Ticket(0);
        }
        self.len -= 1;
        true
    }
}
