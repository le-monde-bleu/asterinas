// SPDX-License-Identifier: MPL-2.0

//! Dispatches network polling to a task using device notifications and timer deadlines.

extern crate alloc;

use alloc::{sync::Arc, vec::Vec};
use core::{
    convert::Infallible,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use aster_bigtcp::{
    iface::{Iface, ScheduleNextPoll},
    socket::{SocketEventObserver, SocketEvents},
};
use aster_deadline_queue::DeadlineQueue;
use aster_event_wait::{Registration, retry};
use aster_virtio_net_iface::register_poll_callback;
use aster_work_state::PendingWork;
use ostd::{
    sync::{LocalIrqDisabled, SpinLock, Waiter, Waker},
    task::{Task, TaskOptions},
    timer,
};

use super::PolledNetwork;

const NO_DEADLINE: u64 = u64::MAX;
const RECEIVE_BUDGET: usize = 64;

pub(super) struct BackgroundPoll(Arc<PollState>);

struct PollState {
    pending: PendingWork,
    deadline_ms: AtomicU64,
    wait_deadlines: SpinLock<DeadlineQueue<Arc<Waker>>, LocalIrqDisabled>,
    #[cfg(feature = "net-poll-metrics")]
    metrics: PollMetrics,
}

#[cfg(feature = "net-poll-metrics")]
#[derive(Default)]
struct PollMetrics {
    device_notifications: AtomicU64,
    callback_polls: AtomicU64,
    background_polls: AtomicU64,
    budget_hits: AtomicU64,
}

impl PollState {
    fn notify(&self) {
        self.pending.publish();
    }

    fn poll(&self, iface: &dyn Iface<PolledNetwork>) {
        if iface.poll_with_rx_budget(RECEIVE_BUDGET) {
            #[cfg(feature = "net-poll-metrics")]
            self.metrics.budget_hits.fetch_add(1, Ordering::Relaxed);
            self.notify();
        }
    }

    fn arm<'a>(
        &'a self,
        deadline: Duration,
        waker: &'a Arc<Waker>,
    ) -> Registration<impl FnOnce() + 'a> {
        self.wait_deadlines.lock().insert(deadline, waker.clone());
        Registration::new(move || self.disarm(deadline, waker))
    }

    fn disarm(&self, deadline: Duration, waker: &Arc<Waker>) {
        self.wait_deadlines
            .lock()
            .remove_matching(deadline, |item| Arc::ptr_eq(item, waker));
    }

    fn tick(&self) {
        let now = crate::time::monotonic();
        let deadline = self.deadline_ms.load(Ordering::Relaxed);
        if deadline != NO_DEADLINE && now.as_millis() >= u128::from(deadline) {
            self.notify();
        }
        loop {
            let expired = self.wait_deadlines.lock().pop_due(now);
            let Some((_, expired)) = expired else {
                break;
            };
            for waker in expired {
                waker.wake_up();
            }
        }
    }
}

/// One-shot wake registrations for a source whose readiness can change.
#[derive(Clone)]
pub struct ReadinessNotifier(ReadinessSource);

/// The subscription side of a readiness notifier.
#[derive(Clone)]
pub struct ReadinessSource(Arc<SpinLock<Vec<ReadinessWaiter>, LocalIrqDisabled>>);

struct ReadinessWaiter {
    waker: Arc<Waker>,
    registration: Option<Arc<()>>,
}

impl ReadinessNotifier {
    /// Subscribes `waker` until the registration is dropped or activity is reported.
    /// Check the readiness predicate after subscribing to avoid losing a wakeup.
    pub fn register<'a>(&'a self, waker: &'a Arc<Waker>) -> impl Drop + use<'a> {
        self.0.register(waker)
    }

    /// Returns a handle that can subscribe to readiness changes.
    pub fn source(&self) -> ReadinessSource {
        self.0.clone()
    }

    /// Wakes all subscribers after a readiness change.
    pub fn notify(&self) {
        let waiters = core::mem::take(&mut *self.0.0.lock());
        for waiter in waiters {
            waiter.waker.wake_up();
        }
    }

    fn subscribe(&self, waker: &Arc<Waker>) {
        let mut waiters = self.0.0.lock();
        if !waiters
            .iter()
            .any(|item| item.registration.is_none() && Arc::ptr_eq(&item.waker, waker))
        {
            waiters.push(ReadinessWaiter {
                waker: waker.clone(),
                registration: None,
            });
        }
    }

    fn unsubscribe(&self, waker: &Arc<Waker>) {
        self.0
            .0
            .lock()
            .retain(|item| item.registration.is_some() || !Arc::ptr_eq(&item.waker, waker));
    }
}

impl ReadinessSource {
    /// Returns whether two handles observe the same source of readiness changes.
    pub fn same_source(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Subscribes to one readiness change. Dropping the guard cancels this subscription.
    /// Check the readiness predicate after registering and register again after a wake
    /// if the predicate still requires waiting.
    pub fn register<'a>(&'a self, waker: &Arc<Waker>) -> impl Drop + use<'a> {
        let registration = Arc::new(());
        self.0.lock().push(ReadinessWaiter {
            waker: waker.clone(),
            registration: Some(registration.clone()),
        });
        Registration::new(move || {
            self.0.lock().retain(|item| {
                !item
                    .registration
                    .as_ref()
                    .is_some_and(|id| Arc::ptr_eq(id, &registration))
            });
        })
    }
}

impl Default for ReadinessNotifier {
    fn default() -> Self {
        Self(ReadinessSource(Arc::new(SpinLock::new(Vec::new()))))
    }
}

impl SocketEventObserver for ReadinessNotifier {
    fn on_events(&self, _events: SocketEvents) {
        self.notify();
    }
}

impl BackgroundPoll {
    pub(super) fn new() -> Self {
        Self(Arc::new(PollState {
            pending: PendingWork::initially_pending(),
            deadline_ms: AtomicU64::new(NO_DEADLINE),
            wait_deadlines: SpinLock::new(DeadlineQueue::new()),
            #[cfg(feature = "net-poll-metrics")]
            metrics: PollMetrics::default(),
        }))
    }

    pub(super) fn start(&self, iface: Arc<dyn Iface<PolledNetwork>>) {
        let state = self.0.clone();
        #[cfg(feature = "direct-net-poll")]
        let callback_iface = iface.clone();
        register_poll_callback(move || {
            #[cfg(feature = "net-poll-metrics")]
            state
                .metrics
                .device_notifications
                .fetch_add(1, Ordering::Relaxed);
            #[cfg(feature = "direct-net-poll")]
            {
                #[cfg(feature = "net-poll-metrics")]
                state.metrics.callback_polls.fetch_add(1, Ordering::Relaxed);
                state.poll(callback_iface.as_ref());
            }
            #[cfg(not(feature = "direct-net-poll"))]
            state.notify();
        });
        let state = self.0.clone();
        timer::register_callback_on_cpu(move || state.tick());

        let state = self.0.clone();
        TaskOptions::new(move || {
            loop {
                if state.pending.take() {
                    #[cfg(feature = "net-poll-metrics")]
                    state
                        .metrics
                        .background_polls
                        .fetch_add(1, Ordering::Relaxed);
                    state.poll(iface.as_ref());
                } else {
                    // Keep an idle task runnable when every application is asleep.
                    ostd::task::halt_cpu();
                }
                // A stream of device notifications can keep the worker runnable.
                Task::yield_now();
            }
        })
        .spawn()
        .expect("failed to start LibOS network polling");
    }

    pub(super) fn notify(&self) {
        self.0.notify();
    }

    #[cfg(feature = "net-poll-metrics")]
    pub(super) fn metrics(&self) -> [u64; 4] {
        let metrics = &self.0.metrics;
        [
            metrics.device_notifications.load(Ordering::Relaxed),
            metrics.callback_polls.load(Ordering::Relaxed),
            metrics.background_polls.load(Ordering::Relaxed),
            metrics.budget_hits.load(Ordering::Relaxed),
        ]
    }

    /// Drives a connection on socket notifications and the active future's deadline.
    pub(super) fn drive<T>(
        &self,
        activity: &ReadinessNotifier,
        mut poll: impl FnMut() -> (Option<T>, Option<Duration>),
    ) -> T {
        let (waiter, waker) = Waiter::new_pair();
        let _socket = Registration::new(|| activity.unsubscribe(&waker));
        let deadline = core::cell::Cell::new(None);

        retry(
            true,
            || {
                activity.subscribe(&waker);
                let (result, next_deadline) = poll();
                deadline.set(next_deadline);
                result
            },
            || {
                let _timer = deadline.get().map(|when| self.0.arm(when, &waker));
                // Recheck after arming. The timer callback may have run just before insertion.
                if !deadline
                    .get()
                    .is_some_and(|when| crate::time::monotonic() >= when)
                {
                    waiter.wait();
                }
                Ok::<_, Infallible>(())
            },
        )
        .unwrap()
    }

    pub(super) fn wait_until<T>(
        &self,
        activity: &ReadinessNotifier,
        deadline: Duration,
        operation: impl FnMut() -> Option<T>,
    ) -> Option<T> {
        self.wait_until_many(core::iter::once(activity), deadline, operation)
    }

    pub(super) fn wait_until_many<'a, T>(
        &self,
        activities: impl Iterator<Item = &'a ReadinessNotifier> + Clone,
        deadline: Duration,
        mut operation: impl FnMut() -> Option<T>,
    ) -> Option<T> {
        if crate::time::monotonic() >= deadline {
            return None;
        }
        if let Some(result) = operation() {
            return Some(result);
        }
        let state = &self.0;
        let (waiter, waker) = Waiter::new_pair();
        let _timer = state.arm(deadline, &waker);
        let _sockets = Registration::new(|| {
            for activity in activities.clone() {
                activity.unsubscribe(&waker);
            }
        });
        waiter
            .wait_until_or_cancelled(
                || {
                    for activity in activities.clone() {
                        activity.subscribe(&waker);
                    }
                    if crate::time::monotonic() >= deadline {
                        Some(None)
                    } else {
                        operation().map(Some)
                    }
                },
                || Ok::<(), ()>(()),
            )
            .unwrap()
    }
}

impl ScheduleNextPoll for BackgroundPoll {
    fn schedule_next_poll(&self, deadline_ms: Option<u64>) {
        self.0
            .deadline_ms
            .store(deadline_ms.unwrap_or(NO_DEADLINE), Ordering::Relaxed);
    }
}
