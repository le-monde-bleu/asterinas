// SPDX-License-Identifier: MPL-2.0

//! Descriptor slots. The caller serializes mutations and owns retirement.
//! Limits restrict installation only, never lookup or removal.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::collections::BTreeSet;
use core::ops::Range;

use aster_util::slot_vec::SlotVec;

#[derive(Debug, PartialEq, Eq)]
pub enum DupError {
    Busy,
    Target,
    Source,
}

/// An exclusively mutated table. Cloning copies slots, not their referents.
#[derive(Debug)]
pub struct FdTable<T>(SlotVec<T>, BTreeSet<usize>);

impl<T: Clone> Clone for FdTable<T> {
    fn clone(&self) -> Self {
        // fork copies only published entries, never the parent opener's claims.
        Self(self.0.clone(), BTreeSet::new())
    }
}

/// All input entries, in order. Only the prefix was installed and detached.
#[derive(Debug)]
pub struct Rollback<T, const N: usize> {
    pub entries: [T; N],
    pub detached: usize,
}

impl<T> Default for FdTable<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> FdTable<T> {
    pub const fn new() -> Self {
        Self(SlotVec::new(), BTreeSet::new())
    }

    pub fn slots_len(&self) -> usize {
        self.0.slots_len()
    }

    pub fn get(&self, fd: usize) -> Option<&T> {
        self.0.get(fd)
    }

    pub fn get_mut(&mut self, fd: usize) -> Option<&mut T> {
        self.0.get_mut(fd)
    }

    pub fn idxes_and_items(&self) -> impl Iterator<Item = (usize, &T)> {
        self.0.idxes_and_items()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.0.iter_mut()
    }

    /// Preview only. After unlocking, revalidate the result before publishing.
    pub fn vacant<const N: usize>(&self, range: Range<usize>) -> Option<[usize; N]> {
        let mut free = range.filter(|&fd| self.get(fd).is_none() && !self.1.contains(&fd));
        let mut fds = [0; N];
        for fd in &mut fds {
            *fd = free.next()?;
        }
        Some(fds)
    }

    /// Reserve an invisible slot. The adapter owns the claim until publish/cancel.
    pub fn reserve(&mut self, range: Range<usize>) -> Option<usize> {
        let [fd] = self.vacant(range)?;
        self.1.insert(fd);
        Some(fd)
    }

    pub fn cancel(&mut self, fd: usize) {
        assert!(self.1.remove(&fd));
    }

    pub fn publish(&mut self, fd: usize, entry: T) {
        self.cancel(fd);
        assert!(self.0.put_at(fd, entry).is_none());
    }

    pub fn remove(&mut self, fd: usize) -> Option<T> {
        self.0.remove(fd)
    }

    /// Return the lowest vacant number, or return ownership on exhaustion.
    pub fn install(&mut self, entry: T, range: Range<usize>) -> Result<usize, T> {
        if self.1.is_empty() {
            return self.0.try_put_in(entry, range);
        }
        let Some([fd]) = self.vacant(range) else {
            return Err(entry);
        };
        self.0.try_put_in(entry, fd..fd + 1)
    }

    /// Atomically replace the target. The adapter handles same-fd syscall rules.
    /// An invalid target takes precedence over an invalid source.
    pub fn duplicate(
        &mut self,
        source: usize,
        target: usize,
        limit: usize,
        make: impl FnOnce(&T) -> T,
    ) -> Result<Option<T>, DupError> {
        if target >= limit {
            return Err(DupError::Target);
        }
        let source = self.get(source).ok_or(DupError::Source)?;
        if self.1.contains(&target) {
            return Err(DupError::Busy);
        }
        let entry = make(source);
        Ok(self.0.put_at(target, entry))
    }

    /// No user callbacks or entry destruction during rollback.
    pub fn install_many<const N: usize>(
        &mut self,
        entries: [T; N],
        range: Range<usize>,
    ) -> Result<[usize; N], Rollback<T, N>> {
        let mut pending = entries.map(Some);
        let mut fds = [0; N];
        for i in 0..N {
            match self.install(pending[i].take().unwrap(), range.clone()) {
                Ok(fd) => fds[i] = fd,
                Err(entry) => {
                    pending[i] = Some(entry);
                    for j in 0..i {
                        pending[j] = self.remove(fds[j]);
                    }
                    return Err(Rollback {
                        entries: pending.map(Option::unwrap),
                        detached: i,
                    });
                }
            }
        }
        Ok(fds)
    }
}

/// Serialize access to the same table for the entire lifetime of a claim.
/// The range is sampled only on reservation, never on publication.
pub trait Access {
    type Entry;
    fn with<R>(&self, op: impl FnOnce(&mut FdTable<Self::Entry>, Range<usize>) -> R) -> R;
}

/// One unpublished slot. Never keep a table guard across backend operations.
#[must_use]
pub struct Reservation<A: Access> {
    owner: A,
    fd: Option<usize>,
}

impl<A: Access> Reservation<A> {
    pub fn acquire(owner: A) -> Option<Self> {
        Self::acquire_with(owner, |_| ()).map(|(claim, ())| claim)
    }

    /// Snapshot a source under the reservation lock (e.g. an accept listener).
    /// The callback must not block or re-enter the table.
    pub fn acquire_with<R>(
        owner: A,
        snapshot: impl FnOnce(&FdTable<A::Entry>) -> R,
    ) -> Option<(Self, R)> {
        let (fd, source) = owner.with(|table, range| {
            let source = snapshot(table);
            (table.reserve(range), source)
        });
        Some((Self { owner, fd: Some(fd?) }, source))
    }

    pub fn publish(mut self, entry: A::Entry) -> usize {
        let fd = self.fd.take().unwrap();
        self.owner.with(|table, _| table.publish(fd, entry));
        fd
    }
}

impl<A: Access> Drop for Reservation<A> {
    fn drop(&mut self) {
        if let Some(fd) = self.fd.take() {
            self.owner.with(|table, _| table.cancel(fd));
        }
    }
}

/// A per-descriptor entry referring to a potentially shared open description.
pub trait Descriptor: Sized {
    type Object: ?Sized;
    type Owner;
    fn object(&self) -> &alloc::sync::Arc<Self::Object>;
    fn on_close(&self, owner: &Self::Owner);
}

/// A detached entry owns one per-close action, independent of final Arc release.
/// Always release the table lock before dropping this value.
#[must_use]
pub struct Detached<T: Descriptor>(T, T::Owner);

impl<T: Descriptor> Detached<T> {
    pub fn new(entry: T, owner: T::Owner) -> Self {
        Self(entry, owner)
    }
}

impl<T: Descriptor> Drop for Detached<T> {
    fn drop(&mut self) {
        self.0.on_close(&self.1);
    }
}

impl<T: Descriptor> FdTable<T> {
    pub fn opened(&self, fd: usize) -> Option<&alloc::sync::Arc<T::Object>> {
        self.get(fd).map(Descriptor::object)
    }

    /// Caller validates the source and supplies fresh slot metadata.
    /// Create no new entry on exhaustion, so failure cannot run a destructor.
    pub fn dup_lowest(
        &mut self,
        fd: usize,
        range: Range<usize>,
        fresh: impl FnOnce(alloc::sync::Arc<T::Object>) -> T,
    ) -> Option<usize> {
        let [target] = self.vacant(range)?;
        let entry = fresh(self.opened(fd)?.clone());
        assert!(self.0.put_at(target, entry).is_none());
        Some(target)
    }

    pub fn detach(&mut self, fd: usize, owner: T::Owner) -> Option<Detached<T>> {
        self.remove(fd).map(|entry| Detached::new(entry, owner))
    }
}
