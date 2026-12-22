// SPDX-License-Identifier: MPL-2.0
//! Request type selects the handler. The map binds an external number
//! to that type in one execution context. No erased payloads or casts.
pub(crate) trait Routine<C> {
    type Output;
    fn serve(self, context: C) -> Self::Output;
}
pub(crate) trait Route<C, R: Routine<C>> {
    const ID: u16;
}
pub(crate) trait Injector {
    fn enter(&self, id: u16);
    fn leave(&self, id: u16);
}
impl Injector for () {
    fn enter(&self, _: u16) {}
    fn leave(&self, _: u16) {}
}
impl<A: Injector, B: Injector> Injector for (A, B) {
    fn enter(&self, id: u16) {
        self.0.enter(id);
        self.1.enter(id);
    }
    fn leave(&self, id: u16) {
        self.1.leave(id);
        self.0.leave(id);
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Unmapped;
pub(crate) struct Dispatcher<M, H>(pub(crate) M, pub(crate) H);
impl<M, H: Injector> Dispatcher<M, H> {
    pub(crate) fn dispatch<C, R: Routine<C>>(
        &self,
        c: C,
        id: u16,
        r: R,
    ) -> Result<R::Output, Unmapped>
    where
        M: Route<C, R>,
    {
        if id != M::ID {
            return Err(Unmapped);
        }
        self.1.enter(id);
        let value = r.serve(c);
        self.1.leave(id);
        Ok(value)
    }
}

// Privileged Create, Yield and Tick retain their statically typed routes.
#[cfg(feature = "flow")]
#[path = "gate.rs"]
pub(crate) mod gate;
