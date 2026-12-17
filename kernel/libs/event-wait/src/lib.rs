// SPDX-License-Identifier: MPL-2.0

//! Event-driven retry and scoped wake registrations.

#![no_std]
#![forbid(unsafe_code)]

/// Resolve the descriptor now, keeping the resulting owner rather than the number.
pub fn resolve<F, O>(fd: Option<F>, lookup: impl FnOnce(F) -> Option<O>) -> Option<O> {
    fd.and_then(lookup)
}

/// K poll registers once and queries thereafter. One-shot sources must rearm
/// on every scan. Keep the returned subscription alive through the park,
/// including notifications between probe and sleep. Errors unwind the guard.
pub fn poll_until<S, T, G, E>(
    state: &mut S,
    rearm: bool,
    mut scan: impl FnMut(&mut S, ProbeMode) -> Result<(Option<T>, G), E>,
    mut park: impl FnMut(&mut S) -> Result<(), E>,
) -> Result<T, E> {
    let mut mode = ProbeMode::Register;
    loop {
        let (result, guard) = scan(state, mode)?;
        if let Some(value) = result {
            return Ok(value);
        }
        park(state)?;
        drop(guard);
        if !rearm {
            mode = ProbeMode::Query;
        }
    }
}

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

/// How a readiness probe should interact with a wake registration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeMode {
    /// Subscribe before checking readiness.
    Register,
    /// Only check readiness.
    Query,
}

/// Counts ready sources while visiting each source once in index order.
///
/// A registering scan asks each source to subscribe before checking it.
/// Once any source is ready, the remaining checks are query-only since
/// the caller can return without waiting. Callers own the wake target and
/// the lifetime of the registrations.
pub fn scan_ready(
    sources: usize,
    mut mode: ProbeMode,
    mut probe: impl FnMut(usize, ProbeMode) -> bool,
) -> usize {
    let mut ready = 0;
    for index in 0..sources {
        if probe(index, mode) {
            ready += 1;
            mode = ProbeMode::Query;
        }
    }
    ready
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

    #[test]
    fn scan_registers_until_ready_and_still_queries_later_sources() {
        let modes = [ProbeMode::Register, ProbeMode::Register, ProbeMode::Query];
        let count = scan_ready(modes.len(), ProbeMode::Register, |index, mode| {
            assert_eq!(mode, modes[index]);
            index > 0
        });
        assert_eq!(count, 2);
    }

    #[test]
    fn scan_registers_every_source_before_a_wait() {
        let mut visited = 0;
        let count = scan_ready(2, ProbeMode::Register, |index, mode| {
            assert_eq!(index, visited);
            assert_eq!(mode, ProbeMode::Register);
            visited += 1;
            false
        });
        assert_eq!(visited, 2);
        assert_eq!(count, 0);
    }

    #[test]
    fn readiness_during_registration_and_after_notification_is_observed() {
        let readable = Cell::new([false; 2]);
        let registered = Cell::new([false; 2]);
        let initial = scan_ready(2, ProbeMode::Register, |index, mode| {
            assert_eq!(mode, ProbeMode::Register);
            let mut sources = registered.get();
            sources[index] = true;
            registered.set(sources);
            if index == 1 {
                // The first source becomes readable after its probe, while
                // the next source is still registering.
                readable.set([true, false]);
            }
            readable.get()[index]
        });
        assert_eq!(initial, 0);
        let ready = retry(
            false,
            || {
                let count = scan_ready(2, ProbeMode::Query, |index, _| readable.get()[index]);
                (count != 0).then_some(count)
            },
            || {
                assert!(registered.get()[0]);
                assert!(readable.get()[0]);
                Ok::<_, ()>(())
            },
        );
        assert_eq!(ready, Ok(1));
    }
}

#[cfg(test)]
mod poll_tests {
    use super::*;
    use core::cell::Cell;

    #[test]
    fn wake_between_scan_and_sleep_and_cancel() {
        for rearm in [false, true] {
            let live = Cell::new(false);
            let pending = Cell::new(false);
            let mut round = 0;
            let result = poll_until(
                &mut round,
                rearm,
                |n, mode| {
                    assert!(!live.replace(true));
                    assert_eq!(mode == ProbeMode::Register, *n == 0 || rearm);
                    pending.set(true);
                    Ok((None::<usize>, Registration::new(|| live.set(false))))
                },
                |n| {
                    assert!(live.get() && pending.replace(false));
                    *n += 1;
                    if *n == 2 { Err(-4) } else { Ok(()) }
                },
            );
            assert_eq!(result, Err(-4));
            assert!(!live.get());
        }
    }
}
