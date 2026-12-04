// SPDX-License-Identifier: MPL-2.0

//! Event-driven retry and scoped wake registrations.

#![no_std]
#![forbid(unsafe_code)]

/// Retries the operation after notifications until it returns a result.
/// The caller must subscribe before the initial readiness check and supply a
/// wait operation that observes any notifications delivered before it sleeps.
/// A wait error stops the retries, including on timeout or cancellation.
pub fn retry<T, E>(
    mut ready: bool,
    mut operation: impl FnMut() -> Option<T>,
    mut wait: impl FnMut() -> Result<(), E>,
) -> Result<T, E> {
    loop {
        if ready && let Some(result) = operation() {
            return Ok(result);
        }
        wait()?;
        ready = true;
    }
}

/// Owns a registration and revokes it on every exit path.
#[must_use = "dropping the guard revokes the registration"]
pub struct Registration<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> Registration<F> {
    pub fn new(revoke: F) -> Self {
        Self(Some(revoke))
    }

    /// Dismisses the cleanup after the caller has revoked the registration.
    pub fn dismiss(mut self) {
        self.0.take();
    }
}

impl<F: FnOnce()> Drop for Registration<F> {
    fn drop(&mut self) {
        if let Some(revoke) = self.0.take() {
            revoke();
        }
    }
}

#[cfg(test)]
mod tests {
    use core::cell::Cell;

    use super::*;

    #[test]
    fn retries_only_after_notification() {
        let notifications = Cell::new(0);
        let result = retry(
            false,
            || (notifications.get() == 2).then_some("ready"),
            || {
                notifications.set(notifications.get() + 1);
                Ok::<_, ()>(())
            },
        );
        assert_eq!(result, Ok("ready"));
    }

    #[test]
    fn immediate_readiness_does_not_wait() {
        assert_eq!(
            retry(true, || Some(42), || -> Result<(), ()> { panic!() }),
            Ok(42)
        );
    }

    #[test]
    fn failed_wait_revokes_registration_without_retrying() {
        let revoked = Cell::new(false);
        let result = {
            let _registration = Registration::new(|| revoked.set(true));
            retry(false, || -> Option<()> { panic!() }, || Err("cancelled"))
        };
        assert_eq!(result, Err("cancelled"));
        assert!(revoked.get());
    }
}
