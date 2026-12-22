// SPDX-License-Identifier: MPL-2.0
//! One request at a time. The adapter owns the paired worker.
pub(crate) struct Channel<T, R> {
    request: super::sync::SpinLock<Option<T>>,
    reply: super::sync::SpinLock<Option<R>>,
    wake: super::sync::WaitQueue,
    done: super::sync::WaitQueue,
}
impl<T: Send, R: Send> Channel<T, R> {
    pub(crate) const fn new() -> Self {
        use super::sync::{SpinLock, WaitQueue};
        Self {
            request: SpinLock::new(None),
            reply: SpinLock::new(None),
            wake: WaitQueue::new(),
            done: WaitQueue::new(),
        }
    }
    pub(crate) fn exchange(&self, t: T) -> R {
        assert!(self.request.lock().replace(t).is_none());
        self.wake.wake_one();
        self.done.wait_until(|| self.reply.lock().take())
    }
    pub(crate) fn take(&self) -> T {
        self.wake.wait_until(|| self.request.lock().take())
    }
    pub(crate) fn complete(&self, r: R) {
        assert!(self.reply.lock().replace(r).is_none());
        self.done.wake_one();
    }
}
