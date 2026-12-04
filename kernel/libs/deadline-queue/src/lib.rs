// SPDX-License-Identifier: MPL-2.0

//! Deadline ordering for callers that supply their own clock and synchronization.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::{
    collections::{BTreeMap, btree_map::Entry},
    vec::Vec,
};
use core::time::Duration;

/// A queue of deadline groups, with entries in insertion order within each group.
pub struct DeadlineQueue<T> {
    groups: BTreeMap<Duration, Group<T>>,
}

struct Group<T> {
    // A single deadline entry needs no separate group buffer.
    first: Option<T>,
    rest: Vec<T>,
}

impl<T> DeadlineQueue<T> {
    pub const fn new() -> Self {
        Self {
            groups: BTreeMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub fn insert(&mut self, deadline: Duration, entry: T) {
        match self.groups.entry(deadline) {
            Entry::Vacant(slot) => {
                slot.insert(Group {
                    first: Some(entry),
                    rest: Vec::new(),
                });
            }
            Entry::Occupied(mut slot) => slot.get_mut().rest.push(entry),
        }
    }

    /// Removes entries at this deadline that match the caller's cancellation condition.
    pub fn remove_matching(&mut self, deadline: Duration, mut matches: impl FnMut(&T) -> bool) {
        let Entry::Occupied(mut slot) = self.groups.entry(deadline) else {
            return;
        };
        let group = slot.get_mut();
        if group.first.as_ref().is_some_and(&mut matches) {
            group.first = None;
        }
        group.rest.retain(|entry| !matches(entry));
        if group.first.is_none() && group.rest.is_empty() {
            slot.remove();
        }
    }

    /// Takes the earliest group if its deadline has elapsed.
    ///
    /// Callers can dispatch the returned entries after releasing the queue lock.
    pub fn pop_due(
        &mut self,
        now: Duration,
    ) -> Option<(Duration, impl Iterator<Item = T> + use<T>)> {
        let first = self.groups.first_entry()?;
        if *first.key() > now {
            return None;
        }
        let (deadline, group) = first.remove_entry();
        Some((deadline, group.first.into_iter().chain(group.rest)))
    }
}

impl<T> Default for DeadlineQueue<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take<T>(queue: &mut DeadlineQueue<T>, now: Duration) -> Option<(Duration, Vec<T>)> {
        queue
            .pop_due(now)
            .map(|(deadline, entries)| (deadline, entries.collect()))
    }

    #[test]
    fn only_due_groups_are_taken_in_deadline_order() {
        let mut queue = DeadlineQueue::new();
        let early = Duration::from_millis(1);
        let late = Duration::from_millis(2);
        queue.insert(late, 3);
        queue.insert(early, 1);
        queue.insert(early, 2);

        assert_eq!(take(&mut queue, Duration::ZERO), None);
        assert_eq!(take(&mut queue, early), Some((early, alloc::vec![1, 2])));
        assert_eq!(take(&mut queue, early), None);
        assert_eq!(take(&mut queue, late), Some((late, alloc::vec![3])));
        assert!(queue.is_empty());
    }

    #[test]
    fn cancellation_and_rearm_are_scoped_to_the_matching_entry() {
        let mut queue = DeadlineQueue::new();
        let deadline = Duration::from_millis(1);
        queue.insert(deadline, 1);
        queue.insert(deadline, 2);
        queue.remove_matching(deadline, |entry| *entry == 1);
        queue.insert(deadline, 3);
        assert_eq!(
            take(&mut queue, deadline),
            Some((deadline, alloc::vec![2, 3]))
        );

        queue.remove_matching(deadline, |entry| *entry == 3);
        queue.insert(deadline, 4);
        queue.remove_matching(deadline, |entry| *entry == 4);
        assert!(queue.is_empty());
    }
}
