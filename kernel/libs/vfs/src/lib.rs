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
