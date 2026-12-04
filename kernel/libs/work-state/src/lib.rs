// SPDX-License-Identifier: MPL-2.0

//! Pending state for deferred work.
//!
//! A pending state belongs to one work source. Its caller owns the queue or
//! payload, any worker wakeup, and the lifetime of the worker.

#![no_std]
#![forbid(unsafe_code)]

use core::sync::atomic::{AtomicBool, Ordering};

/// A coalescing pending bit for a deferred work source.
///
/// Use one protocol per source. A queued source pairs [`Self::try_reserve`]
/// with [`Self::release_reservation`]. A source without an external queue
/// pairs [`Self::publish`] with [`Self::take`].
pub struct PendingWork {
    pending: AtomicBool,
}

impl PendingWork {
    /// Creates a work source with no pending work.
    pub const fn idle() -> Self {
        Self {
            pending: AtomicBool::new(false),
        }
    }

    /// Creates a published source with an initial unit of work pending.
    pub const fn initially_pending() -> Self {
        Self {
            pending: AtomicBool::new(true),
        }
    }

    /// Reserves an idle source for insertion into an external queue.
    ///
    /// Returns false if a reservation is already pending. The queue must
    /// publish the reserved item to its consumer before waking a worker.
    #[inline]
    pub fn try_reserve(&self) -> bool {
        self.pending
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
    }

    /// Releases a reservation after the consumer has removed the item from
    /// its external queue, allowing another submission.
    #[inline]
    pub fn release_reservation(&self) {
        self.pending.store(false, Ordering::Release);
    }

    /// Publishes work for a consumer that uses [`Self::take`].
    ///
    /// Repeated publications before a take are coalesced.
    #[inline]
    pub fn publish(&self) {
        self.pending.store(true, Ordering::Release);
    }

    /// Atomically consumes a pending publication and reports whether work was
    /// available. A publication after the take remains pending.
    #[inline]
    pub fn take(&self) -> bool {
        self.pending.swap(false, Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use self::std::{sync::Barrier, thread};
    use super::PendingWork;

    #[test]
    fn only_one_reservation_is_admitted_until_release() {
        let work = PendingWork::idle();
        assert!(work.try_reserve());
        assert!(!work.try_reserve());

        work.release_reservation();
        assert!(work.try_reserve());
        assert!(!work.try_reserve());
    }

    #[test]
    fn notifications_coalesce_and_work_can_be_repended() {
        let work = PendingWork::initially_pending();
        work.publish();
        assert!(work.take());
        assert!(!work.take());

        work.publish();
        assert!(work.take());
        assert!(!work.take());
    }

    #[test]
    fn publication_racing_with_take_is_consumed_once() {
        let work = PendingWork::idle();
        let start = Barrier::new(2);

        let taken_during_race = thread::scope(|scope| {
            scope.spawn(|| {
                start.wait();
                work.publish();
            });
            start.wait();
            work.take()
        });

        assert_ne!(taken_during_race, work.take());
        assert!(!work.take());
    }
}
