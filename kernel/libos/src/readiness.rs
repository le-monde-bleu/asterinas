// SPDX-License-Identifier: MPL-2.0

//! One-shot readiness subscriptions shared by local descriptors and network sockets.

extern crate alloc;

use alloc::{sync::Arc, vec::Vec};
use aster_event_wait::Registration;
use ostd::sync::{LocalIrqDisabled, SpinLock, Waker};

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

    #[cfg(feature = "background-net")]
    pub(crate) fn subscribe(&self, waker: &Arc<Waker>) {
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

    #[cfg(feature = "background-net")]
    pub(crate) fn unsubscribe(&self, waker: &Arc<Waker>) {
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
    pub fn register(&self, waker: &Arc<Waker>) -> impl Drop + use<> {
        let source = self.clone();
        let registration = Arc::new(());
        self.0.lock().push(ReadinessWaiter {
            waker: waker.clone(),
            registration: Some(registration.clone()),
        });
        Registration::new(move || {
            source.0.lock().retain(|item| {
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
