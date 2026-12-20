// SPDX-License-Identifier: MPL-2.0
//! The event loop or its worker owns the table; changes happen between calls.
type Handler<C, I, O> = fn(&mut C, I) -> O;
pub(crate) struct Registry<C, I, O, const N: usize> {
    entries: [Option<Handler<C, I, O>>; N],
    state: C,
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Range,
    Occupied,
    Missing,
}
impl<C, I, O, const N: usize> Registry<C, I, O, N> {
    pub(crate) fn new(state: C) -> Self {
        Self {
            entries: [None; N],
            state,
        }
    }
    pub(crate) fn register(&mut self, id: usize, h: Handler<C, I, O>) -> Result<(), Error> {
        let slot = self.entries.get_mut(id).ok_or(Error::Range)?;
        if slot.is_some() {
            return Err(Error::Occupied);
        }
        *slot = Some(h);
        Ok(())
    }
    pub(crate) fn replace(
        &mut self,
        id: usize,
        h: Handler<C, I, O>,
    ) -> Result<Handler<C, I, O>, Error> {
        let slot = self
            .entries
            .get_mut(id)
            .ok_or(Error::Range)?
            .as_mut()
            .ok_or(Error::Missing)?;
        Ok(core::mem::replace(slot, h))
    }
    pub(crate) fn remove(&mut self, id: usize) -> Result<(), Error> {
        self.entries
            .get_mut(id)
            .ok_or(Error::Range)?
            .take()
            .ok_or(Error::Missing)?;
        Ok(())
    }
    pub(crate) fn invoke(&mut self, id: usize, input: I) -> Result<O, Error> {
        let h = self
            .entries
            .get(id)
            .ok_or(Error::Range)?
            .ok_or(Error::Missing)?;
        Ok(h(&mut self.state, input))
    }
}
