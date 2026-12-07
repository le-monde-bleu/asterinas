// SPDX-License-Identifier: MPL-2.0

use alloc::sync::Arc;
use core::time::Duration;

use aster_deadline_queue::DeadlineQueue;
use aster_libos::time::monotonic;
use ostd::{
    sync::{LocalIrqDisabled, SpinLock, Waiter, Waker},
    timer,
};

pub struct Deadlines(Arc<SpinLock<DeadlineQueue<Arc<Waker>>, LocalIrqDisabled>>);

impl Deadlines {
    pub fn new() -> Self {
        let deadlines = Self(Arc::new(SpinLock::new(DeadlineQueue::new())));
        let queue = deadlines.0.clone();
        timer::register_callback_on_cpu(move || {
            let now = monotonic();
            loop {
                let due = queue.lock().pop_due(now);
                let Some((_, wakers)) = due else { break };
                for waker in wakers {
                    waker.wake_up();
                }
            }
        });
        deadlines
    }

    pub fn wait(&self, waiter: &Waiter, waker: &Arc<Waker>, deadline: Option<Duration>) {
        let Some(deadline) = deadline else {
            waiter.wait();
            return;
        };
        self.0.lock().insert(deadline, waker.clone());
        if monotonic() < deadline {
            waiter.wait();
        }
        self.0
            .lock()
            .remove_matching(deadline, |registered| Arc::ptr_eq(registered, waker));
    }
}
