// SPDX-License-Identifier: MPL-2.0

//! Type requirements at the assembly boundary.
pub(crate) struct Ranked(pub(crate) u8);
pub(crate) struct Fifo;
pub(crate) struct Priority;
pub(crate) struct Thread;
#[cfg(any(feature = "monitor", feature = "actuator", test))]
pub(crate) struct Event;
pub(crate) fn attributes(value: u8) -> Ranked {
    if cfg!(feature = "priority") {
        bind(Priority, Ranked(value))
    } else {
        bind(Fifo, Ranked(value))
    }
}

#[cfg(any(feature = "slice", test))]
pub(crate) struct Timer(());
#[cfg(any(feature = "slice", test))]
impl Timer {
    pub(crate) fn observed(ticks: usize) -> Option<Self> {
        (ticks != 0).then_some(Self(()))
    }
}
#[cfg(any(feature = "slice", test))]
pub(crate) struct RoundRobin;

pub(crate) trait Accepts<A> {}
impl<A> Accepts<A> for Fifo {}
impl Accepts<Ranked> for Priority {}
#[cfg(any(feature = "slice", test))]
impl Accepts<Timer> for RoundRobin {}

pub(crate) fn bind<P: Accepts<A>, A>(_: P, attr: A) -> A {
    attr
}
pub(crate) trait MayBlock {}
impl MayBlock for Thread {}
pub(crate) fn blocking<C: MayBlock>(_: C) {}
