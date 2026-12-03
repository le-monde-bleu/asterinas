// SPDX-License-Identifier: MPL-2.0

//! Dispatches network polling to a task using device notifications and timer deadlines.

extern crate alloc;

use alloc::{collections::BTreeMap, sync::Arc, vec::Vec};
use core::{
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::Duration,
};

use aster_bigtcp::{
    iface::{Iface, ScheduleNextPoll},
    socket::{SocketEventObserver, SocketEvents},
};
use aster_virtio::device::network::DEVICE_NAME;
use ostd::{
    sync::{LocalIrqDisabled, SpinLock, Waiter, Waker},
    task::{Task, TaskOptions},
    timer::{self, Jiffies},
};

use super::PolledNetwork;

const NO_DEADLINE: u64 = u64::MAX;
const RECEIVE_BUDGET: usize = 64;

pub(super) struct BackgroundPoll(Arc<PollState>);

struct PollState {
    pending: AtomicBool,
    deadline_ms: AtomicU64,
    wait_deadlines: SpinLock<BTreeMap<Duration, Vec<Arc<Waker>>>, LocalIrqDisabled>,
}

impl PollState {
    fn notify(&self) {
        self.pending.store(true, Ordering::Release);
    }

    fn tick(&self) {
        let now = Jiffies::elapsed().as_duration();
        let deadline = self.deadline_ms.load(Ordering::Relaxed);
        if deadline != NO_DEADLINE && now.as_millis() >= u128::from(deadline) {
            self.notify();
        }
        loop {
            let expired = {
                let mut deadlines = self.wait_deadlines.lock();
                let Some((deadline, _)) = deadlines.first_key_value() else {
                    break;
                };
                if *deadline > now {
                    break;
                }
                deadlines.pop_first().unwrap().1
            };
            for waker in expired {
                waker.wake_up();
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct SocketActivity(Arc<SpinLock<Vec<Arc<Waker>>, LocalIrqDisabled>>);

impl Default for SocketActivity {
    fn default() -> Self {
        Self(Arc::new(SpinLock::new(Vec::new())))
    }
}

impl SocketEventObserver for SocketActivity {
    fn on_events(&self, _events: SocketEvents) {
        let waiters = core::mem::take(&mut *self.0.lock());
        for waker in waiters {
            waker.wake_up();
        }
    }
}

struct IoRegistration<'a> {
    state: &'a PollState,
    activity: &'a SocketActivity,
    deadline: Duration,
    waker: Arc<Waker>,
}

impl Drop for IoRegistration<'_> {
    fn drop(&mut self) {
        self.activity
            .0
            .lock()
            .retain(|waker| !Arc::ptr_eq(waker, &self.waker));
        let mut deadlines = self.state.wait_deadlines.lock();
        if let Some(waiters) = deadlines.get_mut(&self.deadline) {
            waiters.retain(|waker| !Arc::ptr_eq(waker, &self.waker));
            if waiters.is_empty() {
                deadlines.remove(&self.deadline);
            }
        }
    }
}

impl BackgroundPoll {
    pub(super) fn new() -> Self {
        Self(Arc::new(PollState {
            pending: AtomicBool::new(true),
            deadline_ms: AtomicU64::new(NO_DEADLINE),
            wait_deadlines: SpinLock::new(BTreeMap::new()),
        }))
    }

    pub(super) fn start(&self, iface: Arc<dyn Iface<PolledNetwork>>) {
        let state = self.0.clone();
        aster_network::register_recv_callback(DEVICE_NAME, move || state.notify());
        let state = self.0.clone();
        aster_network::register_send_callback(DEVICE_NAME, move || state.notify());
        let state = self.0.clone();
        timer::register_callback_on_cpu(move || state.tick());

        let state = self.0.clone();
        TaskOptions::new(move || {
            loop {
                if state.pending.swap(false, Ordering::Acquire) {
                    if iface.poll_with_rx_budget(RECEIVE_BUDGET) {
                        state.notify();
                    }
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

    pub(super) fn wait_until<T>(
        &self,
        activity: &SocketActivity,
        deadline: Duration,
        mut operation: impl FnMut() -> Option<T>,
    ) -> Option<T> {
        if Jiffies::elapsed().as_duration() >= deadline {
            return None;
        }
        if let Some(result) = operation() {
            return Some(result);
        }
        let state = &self.0;
        let (waiter, waker) = Waiter::new_pair();
        state
            .wait_deadlines
            .lock()
            .entry(deadline)
            .or_default()
            .push(waker.clone());
        let _registered = IoRegistration {
            state,
            activity,
            deadline,
            waker: waker.clone(),
        };
        waiter
            .wait_until_or_cancelled(
                || {
                    {
                        let mut waiters = activity.0.lock();
                        if !waiters.iter().any(|item| Arc::ptr_eq(item, &waker)) {
                            waiters.push(waker.clone());
                        }
                    }
                    if Jiffies::elapsed().as_duration() >= deadline {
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
