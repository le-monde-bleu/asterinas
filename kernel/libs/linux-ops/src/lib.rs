// SPDX-License-Identifier: MPL-2.0

//! Linux operations shared by the full kernel and native single-application guests.
//! The caller supplies the active user address space and service implementations.

#![no_std]
#![forbid(unsafe_code)]

use core::time::Duration;

pub mod path_lock;
pub mod writeback;

/// Common Linux tkill/tgkill target check, before namespace/permission lookup.
pub fn valid_thread_target(tgid: Option<u32>, tid: u32) -> bool {
    tid.cast_signed() > 0 && tgid.is_none_or(|id| id.cast_signed() > 0)
}

/// Linux CLOCK_MONOTONIC.
pub const MONOTONIC: i32 = 1;

/// Samples the monotonic clock once and writes a Linux 64-bit timespec.
/// The output operation is fallible, including when the two fields straddle pages.
pub fn clock_gettime_monotonic<E>(
    now: impl FnOnce() -> Duration,
    write: impl FnOnce([i64; 2]) -> Result<(), E>,
    overflow: impl FnOnce() -> E,
) -> Result<(), E> {
    let sample = now();
    let seconds = i64::try_from(sample.as_secs()).map_err(|_| overflow())?;
    write([seconds, i64::from(sample.subsec_nanos())])
}

pub use positioned_io as pread64;
pub use positioned_io as pwrite64;

/// Deliver exactly one notification to the original object after positive
/// progress. Zero-length, EOF and rejected counts produce no event.
pub fn complete_io<F: ?Sized, E>(
    file: &F,
    len: usize,
    count: usize,
    invalid: impl FnOnce() -> E,
    notify: impl FnOnce(&F),
) -> Result<usize, E> {
    if count > len {
        return Err(invalid());
    }
    if count != 0 {
        notify(file);
    }
    Ok(count)
}

/// Performs positioned I/O without moving the open file's cursor.
///
/// Validate the signed offset before lookup and the end after lookup, matching
/// the core's error order. Lookup must release any shared table lock before
/// returning a stable handle. Notify only after a successful nonempty transfer.
pub fn positioned_io<F, E>(
    offset: i64,
    len: usize,
    invalid: impl Fn() -> E,
    lookup: impl FnOnce() -> Result<F, E>,
    transfer: impl FnOnce(&F, usize, usize) -> Result<usize, E>,
    notify: impl FnOnce(&F),
) -> Result<usize, E> {
    let start = usize::try_from(offset).map_err(|_| invalid())?;
    let file = lookup()?;
    let length = i64::try_from(len).map_err(|_| invalid())?;
    offset.checked_add(length).ok_or_else(&invalid)?;
    let count = transfer(&file, start, len)?;
    complete_io(&file, len, count, invalid, notify)
}

/// Nonempty path origin. Policy for empty paths belongs to each syscall.
pub enum PathBase {
    Root,
    Cwd,
    Directory(i32),
}

pub fn path_base(dirfd: i32, path: &str) -> PathBase {
    if path.starts_with('/') {
        PathBase::Root
    } else if dirfd == -100 {
        PathBase::Cwd
    } else {
        PathBase::Directory(dirfd)
    }
}

pub fn creation_mode(mode: u16, umask: u16) -> u16 {
    mode & !umask
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_layout_and_errors() {
        for (t, expected) in [
            (Duration::ZERO, [0, 0]),
            (Duration::from_nanos(999_999_999), [0, 999_999_999]),
            (Duration::from_secs(1), [1, 0]),
            (Duration::from_secs(i64::MAX as u64), [i64::MAX, 0]),
        ] {
            assert_eq!(
                clock_gettime_monotonic(
                    || t,
                    |v| {
                        assert_eq!(v, expected);
                        Ok(())
                    },
                    || 75
                ),
                Ok(())
            );
        }
        assert_eq!(
            clock_gettime_monotonic(|| Duration::MAX, |_| unreachable!(), || 75),
            Err(75)
        );
        assert_eq!(
            clock_gettime_monotonic(|| Duration::ZERO, |_| Err(14), || 75),
            Err(14)
        );
    }

    #[test]
    fn error_order_and_short_io() {
        for (offset, length, fd, io, expected) in [
            (-1, 1, Err(9), Ok(1), Err(22)),
            (i64::MAX, 2, Err(9), Ok(1), Err(9)),
            (i64::MAX, 2, Ok(7), Ok(1), Err(22)),
            (0, 0, Ok(7), Ok(0), Ok(0)),
            (0, 8, Ok(7), Err(14), Err(14)),
            (0, 8, Ok(7), Ok(9), Err(22)),
            (2, 8, Ok(7), Ok(3), Ok(3)),
        ] {
            let mut notified = false;
            let result = pread64(
                offset,
                length,
                || 22,
                || fd,
                |_, _, _| io,
                |_| notified = true,
            );
            assert_eq!(result, expected);
            assert_eq!(notified, matches!(expected, Ok(n) if n > 0));
        }
    }

    // Force the critical interleaving after lookup but before the read.
    // Replacing the slot must not redirect the in-flight operation.
    #[test]
    fn descriptor_reuse_preserves_identity() {
        extern crate alloc;
        use alloc::sync::Arc;
        use core::cell::RefCell;

        let slot = RefCell::new(Arc::new(41));
        let old = Arc::downgrade(&slot.borrow());
        let count = pread64(
            0,
            1,
            || 22,
            || Ok(slot.borrow().clone()),
            |file, _, _| {
                slot.replace(Arc::new(42));
                assert_eq!(**file, 41);
                Ok(1)
            },
            |file| assert_eq!(**file, 41),
        );
        assert_eq!(count, Ok(1));
        assert_eq!(**slot.borrow(), 42);
        assert!(old.upgrade().is_none());
    }
}
