// SPDX-License-Identifier: MPL-2.0
pub struct Defer;
impl<A> Request<A> for Defer {
    fn request(_: &A, _: &A) -> bool {
        false
    }
}
pub struct Higher;
impl<A: Rank> Request<A> for Higher {
    fn request(cur: &A, new: &A) -> bool {
        new.rank() > cur.rank()
    }
}
pub struct Always;
impl<A> Request<A> for Always {
    fn request(_: &A, _: &A) -> bool {
        true
    }
}

#[derive(Clone, Copy)]
pub enum Event {
    Spawn,
    Wake,
    Tick,
}

/// Queue ordering, three independent reschedule hooks and exit successor.
/// Only the adapter is allowed to commit a decision.
pub struct Schedule<Q, S, W, T, E>(PhantomData<(Q, S, W, T, E)>);

pub trait Policy<A> {
    fn request(event: Event, cur: &A, new: &A) -> bool;
    fn pick(ready: &[A], after_exit: bool) -> Option<usize>;
}
impl<A, Q: Select<A>, S: Request<A>, W: Request<A>, T: Request<A>, E: Select<A>> Policy<A>
    for Schedule<Q, S, W, T, E>
{
    fn request(event: Event, cur: &A, new: &A) -> bool {
        match event {
            Event::Spawn => S::request(cur, new),
            Event::Wake => W::request(cur, new),
            Event::Tick => T::request(cur, new),
        }
    }
    fn pick(ready: &[A], after_exit: bool) -> Option<usize> {
        if after_exit {
            E::pick(ready)
        } else {
            Q::pick(ready)
        }
    }
}
