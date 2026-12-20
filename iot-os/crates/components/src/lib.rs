// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]

//! Static composition over immutable inputs. No queue or device authority.
use core::{alloc::Layout, marker::PhantomData};

use iot_api::{Device, FreeRegions, Message, Placement, Rank, Request, Select, Stage};

pub struct Oldest;
impl<A> Select<A> for Oldest {
    fn pick(ready: &[A]) -> Option<usize> {
        (!ready.is_empty()).then_some(0)
    }
}
pub struct Highest;
impl<A: Rank> Select<A> for Highest {
    fn pick(ready: &[A]) -> Option<usize> {
        ready
            .iter()
            .enumerate()
            .min_by_key(|(_, p)| u8::MAX - p.rank())
            .map(|(i, _)| i)
    }
}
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

/// Scan a bounded pool in either direction, skipping unsuitable regions.
pub struct Scan<const BYTES: usize, const UNIT: usize, const REVERSE: bool>;
impl<const B: usize, const U: usize, const R: bool> Placement for Scan<B, U, R> {
    fn propose(view: &impl FreeRegions, layout: Layout) -> Option<usize> {
        const {
            assert!(U.is_power_of_two() && B > 0 && B.is_multiple_of(U));
        }
        let mut offsets = (0..B).step_by(U);
        if R {
            offsets.rev().find(|&i| view.fits(i, layout))
        } else {
            offsets.find(|&i| view.fits(i, layout))
        }
    }
}

/// Recursive, typed service composition. State belongs to each stage.
#[derive(Default)]
pub struct Then<L, R>(pub L, pub R);
impl<I, L: Stage<I>, R: Stage<L::Output>> Stage<I> for Then<L, R> {
    type Output = R::Output;
    fn apply(&mut self, input: I) -> Self::Output {
        self.1.apply(self.0.apply(input))
    }
}

#[derive(Default)]
pub struct Decode<const MAGIC: u16>;
impl<const MAGIC: u16> Stage<[u8; 8]> for Decode<MAGIC> {
    type Output = Message;
    fn apply(&mut self, [a, b, c, d, e, f, g, h]: [u8; 8]) -> Message {
        let kind = if u16::from_le_bytes([a, b]) == MAGIC {
            u16::from_le_bytes([c, d])
        } else {
            0
        };
        Message {
            kind,
            value: u32::from_le_bytes([e, f, g, h]),
        }
    }
}

/// Route only the service identifiers admitted by this image.
#[derive(Default)]
pub struct Route<const MASK: u64>;
impl<const MASK: u64> Stage<Message> for Route<MASK> {
    type Output = Message;
    fn apply(&mut self, mut message: Message) -> Message {
        if message.kind >= 64 || MASK & (1u64 << message.kind) == 0 {
            message.kind = 0;
        }
        message
    }
}

#[derive(Default)]
pub struct Handler<D>(pub D);
impl<D: Device> Stage<Message> for Handler<D> {
    type Output = u16;
    fn apply(&mut self, m: Message) -> u16 {
        self.0.handle(m)
    }
}

/// Upper bound for the slab classes used by a kernel heap. Zero selects pages only.
pub struct SlabThrough<const BYTES: usize>;
impl<const BYTES: usize> iot_api::SlabLimit for SlabThrough<BYTES> {
    const MAX: usize = BYTES;
}

pub struct RecentFirst;
impl iot_api::PartialOrder for RecentFirst {
    const OLDEST_FIRST: bool = false;
}

pub struct Rotate;
impl iot_api::PartialOrder for Rotate {
    const OLDEST_FIRST: bool = true;
}

pub struct ReleaseEmpty;
impl iot_api::Reclaim for ReleaseEmpty {
    const KEEP_ONE: bool = false;
}

pub struct KeepOne;
impl iot_api::Reclaim for KeepOne {
    const KEEP_ONE: bool = true;
}

/// Choose the smallest or largest suitable free run. Break ties by
/// lowest aligned offset. The owning kernel revalidates the proposal.
pub struct Fit<const BYTES: usize, const UNIT: usize, const LARGEST: bool>;
impl<const B: usize, const U: usize, const W: bool> Placement for Fit<B, U, W> {
    fn propose(view: &impl FreeRegions, layout: Layout) -> Option<usize> {
        const {
            assert!(U.is_power_of_two() && B > 0 && B.is_multiple_of(U));
        }
        let unit = Layout::from_size_align(U, U).ok()?;
        let mut best = None;
        let mut pos = 0;
        while pos < B {
            if !view.fits(pos, unit) {
                pos += U;
                continue;
            }
            let start = pos;
            let mut candidate = None;
            while pos < B && view.fits(pos, unit) {
                if candidate.is_none() && view.fits(pos, layout) {
                    candidate = Some(pos);
                }
                pos += U;
            }
            let length = pos - start;
            if let Some(offset) = candidate
                && best.is_none_or(|(n, _)| if W { length > n } else { length < n })
            {
                best = Some((length, offset));
            }
        }
        best.map(|(_, offset)| offset)
    }
}

/// Standard implementations share the public client contracts.
pub struct Standard;
impl iot_api::TaskAttribute for Standard {
    type Value = u8;
    fn label(value: u8) -> u32 {
        u32::from(value)
    }
}
impl iot_api::TaskInitializer for Standard {
    fn init(rank: u8) -> Result<u8, iot_api::Denied> {
        Ok(rank)
    }
}
impl iot_api::TaskFinalizer for Standard {
    fn finish(_: u8) {}
}
impl iot_api::SchedulerEventHandler for Standard {
    const PREEMPT_HIGHER: bool = true;
    const QUANTUM: u8 = 0;
}
impl iot_api::ServiceRoutine for Standard {
    fn call(value: u32) -> Result<u32, iot_api::Denied> {
        Ok(value)
    }
}
impl iot_api::ServiceInjector for Standard {
    fn enter(_: u16) {}
    fn leave(_: u16) {}
}
impl iot_api::EventHandler for Standard {
    fn map(value: u32) -> u32 {
        value
    }
}
impl iot_api::AdmissionPolicy for Standard {
    fn accept(used: usize, capacity: usize) -> bool {
        used < capacity
    }
}
