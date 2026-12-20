// SPDX-License-Identifier: MPL-2.0
//! Each successful initializer owns its matching finalizer (Drop).
use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Full,
    Invalid,
    Build,
}

pub(crate) trait Init<A> {
    type Guard;
    fn init(&self, attrs: &A) -> Result<Self::Guard, Error>;
}

pub(crate) struct Chain<L, R>(pub(crate) L, pub(crate) R);
impl<A, L: Init<A>, R: Init<A>> Init<A> for Chain<L, R> {
    // Tuple fields drop in declaration order. Failed R drops L immediately.
    type Guard = (R::Guard, L::Guard);
    fn init(&self, a: &A) -> Result<Self::Guard, Error> {
        let first = self.0.init(a)?;
        Ok((self.1.init(a)?, first))
    }
}

pub(crate) struct Slots<const N: usize> {
    busy: AtomicUsize,
}
impl<const N: usize> Slots<N> {
    pub(crate) const fn new() -> Self {
        assert!(N > 0 && N <= usize::BITS as usize);
        Self {
            busy: AtomicUsize::new(0),
        }
    }
    pub(crate) fn live(&self) -> usize {
        self.busy.load(SeqCst).count_ones() as usize
    }
}
pub(crate) struct Slot<'a>(&'a AtomicUsize, pub(crate) u8);
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_and(!(1usize << self.1), SeqCst);
    }
}
impl<'a, A, const N: usize> Init<A> for &'a Slots<N> {
    type Guard = Slot<'a>;
    fn init(&self, _: &A) -> Result<Self::Guard, Error> {
        let bits = self
            .busy
            .try_update(SeqCst, SeqCst, |bits| {
                ((bits.trailing_ones() as usize) < N)
                    .then(|| bits | (1usize << bits.trailing_ones()))
            })
            .map_err(|_| Error::Full)?;
        Ok(Slot(&self.busy, bits.trailing_ones() as u8))
    }
}

/// Prepare before publication. A rejected launch drops the unopened entry.
pub(crate) struct Controller<I>(pub(crate) I);
impl<I> Controller<I> {
    pub(crate) fn prepare<A, F: FnOnce()>(
        &self,
        a: &A,
        body: F,
    ) -> Result<Entry<I::Guard, F>, Error>
    where
        I: Init<A>,
    {
        Ok(Entry {
            guard: self.0.init(a)?,
            body,
        })
    }
}
pub(crate) struct Entry<G, F> {
    guard: G,
    body: F,
}
impl<G, F: FnOnce()> Entry<G, F> {
    pub(crate) fn guard(&self) -> &G {
        &self.guard
    }
    pub(crate) fn run(self) {
        (self.body)();
        drop(self.guard);
    }
}
