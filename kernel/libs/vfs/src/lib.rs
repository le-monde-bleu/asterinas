// SPDX-License-Identifier: MPL-2.0

//! VFS mechanisms shared by the namespace and single-root adapters.
#![no_std]
#![forbid(unsafe_code)]

pub mod path {
    /// Keep the directory requirement even when a slash terminates the path.
    pub fn component(path: &str) -> (&str, &str, bool) {
        if let Some((prefix, suffix)) = path.split_once('/') {
            (prefix, suffix.trim_start_matches('/'), true)
        } else {
            (path, "", false)
        }
    }

    /// The caller supplies its root-clamped parent and stable child lookup.
    /// Search authorization precedes even "." and "..".
    pub fn lookup<T, E>(
        name: &str,
        search: impl FnOnce() -> Result<(), E>,
        here: impl FnOnce() -> Result<T, E>,
        parent: impl FnOnce() -> Result<T, E>,
        child: impl FnOnce(&str) -> Result<T, E>,
    ) -> Result<T, E> {
        search()?;
        match name {
            "." => here(),
            ".." => parent(),
            _ => child(name),
        }
    }

    pub fn check_name<E>(name: &str, limit: usize, too_long: E) -> Result<(), E> {
        if name.len() > limit { Err(too_long) } else { Ok(()) }
    }
}

pub mod locks {
    /// FileRange endpoints are exclusive. Never add one to the EOF sentinel.
    pub fn overlaps(a: (usize, usize), b: (usize, usize)) -> bool {
        a.0 < b.1 && a.1 > b.0
    }

    pub fn first<T>(items: impl IntoIterator<Item = T>, conflicts: impl FnMut(&T) -> bool) -> Option<T> {
        items.into_iter().find(conflicts)
    }
}

pub mod writeback {
    use core::sync::atomic::{AtomicUsize, Ordering};

    /// One counter per backing object. Failed accepted batches advance it.
    /// Equal samples represent no new failure within a counter wrap.
    #[derive(Default)]
    pub struct Errors(AtomicUsize);

    /// One cursor per open description, shared by dup aliases.
    pub struct Cursor(AtomicUsize);

    impl Errors {
        pub fn record(&self) {
            self.0.fetch_add(1, Ordering::Release);
        }

        pub fn subscribe(&self) -> Cursor {
            Cursor(AtomicUsize::new(self.0.load(Ordering::Acquire)))
        }

        pub fn consume(&self, cursor: &Cursor) -> bool {
            let mut prior = cursor.0.load(Ordering::Acquire);
            loop {
                let now = self.0.load(Ordering::Acquire);
                if prior == now {
                    return false;
                }
                match cursor.0.compare_exchange(prior, now, Ordering::AcqRel, Ordering::Acquire) {
                    Ok(_) => return true,
                    Err(actual) => prior = actual,
                }
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Stage {
        Prepared,
        Submitting,
    }

    impl Stage {
        /// Only the submitter owns the in-flight bit. Preparation owns dirty data.
        pub fn rollback(self, dirty: impl FnOnce(), cancel: impl FnOnce()) {
            dirty();
            if self == Self::Submitting {
                cancel();
            }
        }
    }

    /// Scope the visited set to one sync. An error terminates this traversal,
    /// and a retry must start with a fresh set.
    pub fn once<K, E>(
        key: K,
        visit: impl FnOnce(K) -> bool,
        sync: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), E> {
        if visit(key) {
            sync()?;
        }
        Ok(())
    }
}

/// Checks on a resolved tail. Creation of an absent tail stays under its
/// provider's directory guard, not under the descriptor-table lock.
pub mod open {
    #[derive(Debug, PartialEq, Eq)]
    pub enum Error { Exists, IsDirectory, NotDirectory }

    pub fn existing(create: bool, exclusive: bool, directory: bool, is_dir: bool)
        -> Result<(), Error>
    {
        if create && exclusive {
            Err(Error::Exists)
        } else if create && is_dir {
            Err(Error::IsDirectory)
        } else if directory && !is_dir {
            Err(Error::NotDirectory)
        } else {
            Ok(())
        }
    }

    /// The caller retains exclusive access to the parent through publication.
    pub fn insert<D, T, E>(
        directory: &mut D,
        present: impl FnOnce(&D) -> bool,
        exists: impl FnOnce() -> E,
        construct: impl FnOnce() -> Result<T, E>,
        publish: impl FnOnce(&mut D, &T),
    ) -> Result<T, E> {
        if present(directory) {
            return Err(exists());
        }
        let node = construct()?;
        publish(directory, &node);
        Ok(node)
    }
}

pub fn read_window(size: usize, offset: usize, count: usize) -> (usize, usize) {
    let start = size.min(offset);
    (start, count.min(size - start))
}

#[cfg(feature = "record-lock")]
pub mod record {
    use super::locks;

    /// The position of a range (say A) relative another overlapping range (say B).
    #[derive(Debug)]
    pub enum OverlapWith {
        /// The position where range A is to the left of B (A.start <= B.start && A.end < B.end).
        ToLeft,
        /// The position where range A is to the right of B (A.start > B.start && A.end >= B.end).
        ToRight,
        /// The position where range A is in the middle of B (A.start > B.start && A.end < B.end).
        InMiddle,
        /// The position where range A includes B (A.start <= B.start && A.end >= B.end).
        Includes,
    }

    pub fn relation(a: (usize, usize), b: (usize, usize)) -> Option<OverlapWith> {
        if !locks::overlaps(a, b) { return None; }
        Some(match (a.0 <= b.0, a.1 >= b.1) {
            (true, false) => OverlapWith::ToLeft,
            (false, false) => OverlapWith::InMiddle,
            (false, true) => OverlapWith::ToRight,
            (true, true) => OverlapWith::Includes,
        })
    }

    /// Keep both fragments when a new lock replaces the middle of an old one.
    pub fn subtract(a: (usize, usize), old: (usize, usize)) -> [Option<(usize, usize)>; 2] {
        use OverlapWith::*;
        match relation(a, old) {
            None => [Some(old), None],
            Some(ToLeft) => [None, Some((a.1, old.1))],
            Some(ToRight) => [Some((old.0, a.0)), None],
            Some(InMiddle) => [Some((old.0, a.0)), Some((a.1, old.1))],
            Some(Includes) => [None, None],
        }
    }
}

#[cfg(feature = "block-layout")]
pub mod ext2 {
    #[derive(Clone, Copy)]
    pub enum Phase { Data, Indirect, Metadata }

    /// Fail before publishing metadata when a prerequisite fails.
    pub fn sync<E>(mut run: impl FnMut(Phase) -> Result<(), E>) -> Result<(), E> {
        run(Phase::Data)?;
        run(Phase::Indirect)?;
        run(Phase::Metadata)
    }

    pub const fn minimum(name: usize) -> usize {
        (8 + name).next_multiple_of(4)
    }

    /// Validate a header before using any of its lengths to index the block.
    pub fn valid(used: bool, name: u8, len: usize, remaining: usize) -> bool {
        len.is_multiple_of(4) && (!used || name != 0)
            && len >= minimum(usize::from(name)) && len <= remaining
    }

    /// Cap by the group and superblock, then back off on fragmentation.
    pub fn allocate<T>(
        requested: usize, group: usize, free: usize, total: usize,
        mut reserve: impl FnMut(usize) -> Option<T>,
    ) -> Option<T> {
        let mut count = requested.min(group).min(free).min(total);
        while count != 0 {
            if let Some(range) = reserve(count) { return Some(range); }
            count /= 2;
        }
        None
    }
}

#[cfg(feature = "page-cache")]
pub mod cache {
    /// Check again under the provider guard. Only the caller observing a
    /// vacant page may initialize it, and errors do not publish a page.
    pub fn acquire<G, T, E>(
        lock: impl FnOnce() -> G,
        hit: impl FnOnce(&mut G) -> Option<T>,
        initialize: impl FnOnce(G) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut guard = lock();
        if let Some(value) = hit(&mut guard) { return Ok(value); }
        initialize(guard)
    }

    /// Portion of a partial boundary page whose stale bytes must be cleared.
    pub fn zero_tail(old: usize, new: usize, page: usize) -> Option<core::ops::Range<usize>> {
        let lo = old.min(new);
        let hi = old.max(new);
        let offset = lo % page;
        if lo == hi || offset == 0 { return None; }
        Some(lo..hi.min(lo.saturating_add(page - offset)))
    }
}
