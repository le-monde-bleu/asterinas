// SPDX-License-Identifier: MPL-2.0

//! File operations after descriptor resolution. The adapters own the guard,
//! user access, error encoding, and wakeups. No table or VFS dependency.
#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "regular")]
pub mod regular {
    /// Per-operation view of the pinned description, never stored in a slot.
    pub struct Access {
        pub path_only: bool,
        pub readable: bool,
        pub writable: bool,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Offset {
        Sequential,
        At(usize),
    }

    impl Access {
        /// InodeHandle checks access even for zero length. A positional caller
        /// validates seekability first. Stream operations never move a cursor.
        pub fn plan(&self, write: bool, explicit: Option<usize>, uses_cursor: bool) -> Option<Offset> {
            if self.path_only || !(if write { self.writable } else { self.readable }) {
                return None;
            }
            Some(match explicit {
                Some(at) => Offset::At(at),
                None if uses_cursor => Offset::Sequential,
                None => Offset::At(0),
            })
        }
    }

    impl Offset {
        /// Only the sequential arm may acquire the offset lock or select EOF.
        pub fn run<T, F: FnOnce(usize) -> T>(
            self,
            operation: F,
            sequential: impl FnOnce(F) -> T,
        ) -> T {
            match self {
                Self::At(at) => operation(at),
                Self::Sequential => sequential(operation),
            }
        }
    }
}

#[cfg(feature = "eventfd")]
pub mod eventfd {
    pub const MAX: u64 = u64::MAX - 1;

    #[derive(Debug, PartialEq, Eq)]
    pub struct Ready {
        pub read: bool,
        pub write: bool,
        pub error: bool,
    }

    pub fn readiness(value: u64) -> Ready {
        Ready { read: value != 0, write: value < MAX, error: value == u64::MAX }
    }

    /// Caller holds the counter lock. Notify and copy out after committing.
    pub fn consume(counter: &mut u64, semaphore: bool) -> Option<u64> {
        if *counter == 0 {
            return None;
        }
        let taken = if semaphore { 1 } else { *counter };
        *counter -= taken;
        Some(taken)
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum AddError {
        Invalid,
        WouldBlock,
    }

    /// User writes only. IRQ-side signal may independently reach u64::MAX.
    pub fn add(counter: &mut u64, value: u64) -> Result<(), AddError> {
        if value > MAX {
            return Err(AddError::Invalid);
        }
        let next = counter.checked_add(value).filter(|n| *n <= MAX)
            .ok_or(AddError::WouldBlock)?;
        *counter = next;
        Ok(())
    }
}
