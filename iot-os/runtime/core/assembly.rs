// SPDX-License-Identifier: MPL-2.0

//! Bounded resource authorities for single-CPU component assemblies.
//! A policy gets opaque candidates, never references into mutable metadata.
#![forbid(unsafe_code)]

use core::{
    alloc::Layout,
    sync::atomic::{AtomicUsize, Ordering},
};

/// A rejected proposal leaves the authority unchanged.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Reject {
    /// Capacity or generation space exhausted.
    Full,
    /// No longer ready, or from a different authority.
    Stale,
    /// A live owner already holds this resource.
    Busy,
    /// The request cannot be represented by this pool.
    Range,
    /// Requested alignment is not satisfied.
    Alignment,
    /// The proposed queue is not a permutation of the ready set.
    Membership,
}

// Shared across table instances. Never wrap or reissue an identity.
fn fresh() -> Result<usize, Reject> {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
        .map_err(|_| Reject::Full)
}

/// Single-use dispatch candidate. Copies become invalid together.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Ticket(usize);

#[path = "policies/ready.rs"]
pub(crate) mod queues;
use queues::{Packed, QueueStore};

/// Snapshot of the waiting set, in admission order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Ready<const N: usize> {
    items: [Ticket; N],
    len: usize,
}

impl<const N: usize> Ready<N> {
    const EMPTY: Self = Self {
        items: [Ticket(0); N],
        len: 0,
    };
    /// Only the live prefix can be proposed.
    pub(crate) fn items(&self) -> &[Ticket] {
        &self.items[..self.len]
    }
    fn push(&mut self, id: Ticket) {
        self.items[self.len] = id;
        self.len += 1;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    Ready(Ticket),
    Running,
    Blocked,
}

/// One owner per live task. Even requeueing the same task mints a new ticket.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Tasks<T, const N: usize, S = Packed<N>> {
    slots: [Option<(T, State)>; N],
    ready: S,
}
impl<T: Eq, const N: usize, S: QueueStore<N>> Tasks<T, N, S> {
    /// Create an empty table. The owner supplies external synchronization.
    pub(crate) const fn new() -> Self {
        Self {
            slots: [const { None }; N],
            ready: S::EMPTY,
        }
    }
    /// Copy the ready list before consulting a policy.
    pub(crate) fn ready(&self) -> Ready<N> {
        self.ready.snapshot()
    }
    /// Register a previously unowned task.
    pub(crate) fn spawn(&mut self, task: T) -> Result<Ticket, Reject> {
        if self.slots.iter().flatten().any(|(t, _)| t == &task) {
            return Err(Reject::Busy);
        }
        let slot = self
            .slots
            .iter_mut()
            .find(|s| s.is_none())
            .ok_or(Reject::Full)?;
        let id = Ticket(fresh()?);
        *slot = Some((task, State::Ready(id)));
        self.ready.push(id);
        Ok(id)
    }
    /// Admit only a blocked task, once.
    pub(crate) fn wake(&mut self, task: &T) -> Result<Ticket, Reject> {
        let (_, state) = self
            .slots
            .iter_mut()
            .flatten()
            .find(|(t, _)| t == task)
            .ok_or(Reject::Stale)?;
        if *state != State::Blocked {
            return Err(Reject::Busy);
        }
        let id = Ticket(fresh()?);
        *state = State::Ready(id);
        self.ready.push(id);
        Ok(id)
    }
    fn lookup(&self, state: State) -> Option<&T> {
        self.slots
            .iter()
            .flatten()
            .find(|(_, s)| *s == state)
            .map(|(t, _)| t)
    }
    /// Borrow the running task.
    pub(crate) fn current(&self) -> Option<&T> {
        self.lookup(State::Running)
    }
    /// Inspect a candidate only while it remains ready.
    pub(crate) fn candidate(&self, id: Ticket) -> Option<&T> {
        self.lookup(State::Ready(id))
    }
    /// Commit a valid selection and requeue the previous running task.
    pub(crate) fn dispatch(&mut self, id: Ticket) -> Result<(), Reject> {
        if self.candidate(id).is_none() {
            return Err(Reject::Stale);
        }
        let previous = self
            .slots
            .iter_mut()
            .flatten()
            .find(|(_, s)| *s == State::Running);
        let next = if previous.is_some() {
            Some(Ticket(fresh()?))
        } else {
            None
        };
        if !self.ready.remove(id) {
            return Err(Reject::Stale);
        }
        if let (Some((_, state)), Some(ticket)) = (previous, next) {
            *state = State::Ready(ticket);
            self.ready.push(ticket);
        }
        let (_, state) = self
            .slots
            .iter_mut()
            .flatten()
            .find(|(_, s)| *s == State::Ready(id))
            .unwrap();
        *state = State::Running;
        Ok(())
    }
    /// Block the current task, retaining its registration.
    pub(crate) fn block(&mut self) -> Result<(), Reject> {
        let (_, state) = self
            .slots
            .iter_mut()
            .flatten()
            .find(|(_, s)| *s == State::Running)
            .ok_or(Reject::Stale)?;
        *state = State::Blocked;
        Ok(())
    }
    /// Retire a running task and release its slot.
    pub(crate) fn exit(&mut self) -> Option<T> {
        self.slots
            .iter_mut()
            .find(|slot| matches!(slot, Some((_, State::Running))))?
            .take()
            .map(|(t, _)| t)
    }
    /// Accept a policy migration only if the entire waiting set fits exactly once.
    pub(crate) fn migrate(&mut self, order: &[Ticket], capacity: usize) -> Result<(), Reject> {
        let ready = self.ready();
        if capacity < ready.len {
            return Err(Reject::Full);
        }
        if order.len() != ready.len
            || order
                .iter()
                .enumerate()
                .any(|(i, t)| !ready.items().contains(t) || order[..i].contains(t))
        {
            return Err(Reject::Membership);
        }
        self.ready.replace(order);
        Ok(())
    }
}

/// Snapshot of a 256-byte pool with sixteen 16-byte allocation units.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Free {
    used: u16,
    epoch: usize,
}

/// Untrusted proposal. The epoch binds it to a particular pool state.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Region {
    offset: usize,
    epoch: usize,
}
impl Free {
    /// Propose a byte offset. Commit always repeats the checks.
    pub(crate) fn propose(&self, offset: usize) -> Region {
        Region {
            offset,
            epoch: self.epoch,
        }
    }
    /// Determine if the proposed layout currently fits.
    #[cfg(any(feature = "gateway", feature = "runtime", test))]
    pub(crate) fn fits(&self, offset: usize, layout: Layout) -> bool {
        self.mask(offset, layout).is_ok()
    }
    fn mask(&self, offset: usize, layout: Layout) -> Result<u16, Reject> {
        if layout.size() == 0
            || offset
                .checked_add(layout.size())
                .is_none_or(|end| end > 256)
        {
            return Err(Reject::Range);
        }
        if layout.align() > 256 || !offset.is_multiple_of(layout.align().max(16)) {
            return Err(Reject::Alignment);
        }
        let bits = (((1u32 << layout.size().div_ceil(16)) - 1) << (offset / 16)) as u16;
        if self.used & bits != 0 {
            return Err(Reject::Busy);
        }
        Ok(bits)
    }
}

#[repr(align(256))]
struct Storage([u8; 256]);

/// Linear grant. Only the issuing pool can access or release it.
#[derive(Debug)]
#[must_use]
pub(crate) struct Block {
    owner: usize,
    offset: usize,
    len: usize,
    mask: u16,
}

#[cfg(any(feature = "mem-pool", test))]
impl Free {
    pub(crate) fn after_take(&self, offset: usize, layout: Layout) -> Result<u16, Reject> {
        Ok(self.used | self.mask(offset, layout)?)
    }
    pub(crate) fn after_release(&self, grant: &Block) -> u16 {
        self.used & !grant.mask
    }
}

/// Fixed storage with a single allocation bitmap. No heap or raw pointers.
pub(crate) struct Pool {
    data: Storage,
    owner: usize,
    free: Free,
}
impl Pool {
    /// Construct a disjoint authority.
    pub(crate) fn new() -> Result<Self, Reject> {
        let owner = fresh()?;
        Ok(Self {
            data: Storage([0; 256]),
            owner,
            free: Free {
                used: 0,
                epoch: owner,
            },
        })
    }
    /// Take a snapshot to use after releasing the pool lock.
    pub(crate) fn view(&self) -> Free {
        self.free
    }
    /// Recheck the trusted request and policy proposal before changing any bytes.
    pub(crate) fn commit(&mut self, layout: Layout, region: Region) -> Result<Block, Reject> {
        let mask = self.free.mask(region.offset, layout)?;
        if self.free.epoch != region.epoch {
            return Err(Reject::Stale);
        }
        self.free.epoch = fresh()?;
        self.free.used |= mask;
        Ok(Block {
            owner: self.owner,
            offset: region.offset,
            len: layout.size(),
            mask,
        })
    }
    /// A borrow cannot outlive the pool or the grant.
    pub(crate) fn bytes<'a>(&'a mut self, block: &'a Block) -> Result<&'a mut [u8], Reject> {
        if block.owner != self.owner {
            return Err(Reject::Stale);
        }
        Ok(&mut self.data.0[block.offset..block.offset + block.len])
    }
    /// Consume a grant and scrub its contents. Return the grant on failure.
    pub(crate) fn release(&mut self, block: Block) -> Result<(), Block> {
        if block.owner != self.owner {
            return Err(block);
        }
        let Ok(epoch) = fresh() else {
            return Err(block);
        };
        self.free.epoch = epoch;
        self.data.0[block.offset..block.offset + block.len].fill(0);
        self.free.used &= !block.mask;
        Ok(())
    }
}

// Leases cover resources in the board's declared namespace, not arbitrary MMIO.
static CLAIMED: AtomicUsize = AtomicUsize::new(0);

/// An exclusive set of board resources, released together on drop.
#[derive(Debug)]
pub(crate) struct Lease<const MASK: usize>(());

impl<const MASK: usize> Lease<MASK> {
    /// Acquire all requested bits or none. Zero denotes an invalid binding.
    pub(crate) fn claim() -> Result<Self, Reject> {
        if MASK == 0 {
            return Err(Reject::Range);
        }
        CLAIMED
            .try_update(Ordering::AcqRel, Ordering::Acquire, |held| {
                (held & MASK == 0).then_some(held | MASK)
            })
            .map_err(|_| Reject::Busy)?;
        Ok(Self(()))
    }
}
impl<const MASK: usize> Drop for Lease<MASK> {
    fn drop(&mut self) {
        CLAIMED.fetch_and(!MASK, Ordering::Release);
    }
}
