// SPDX-License-Identifier: MPL-2.0
//! Sparse level index over a snapshot of the authoritative ready tickets.
//! No allocation or access to task handles under the scheduler lock.
use core::marker::PhantomData;

pub(crate) trait Maker {
    type Policy: Copy;
    fn create(rank: u8) -> Self::Policy;
    fn select(policy: Self::Policy, members: u8) -> usize;
}

pub(crate) struct ByParity<const REVERSE_ODD: bool>;
impl<const R: bool> Maker for ByParity<R> {
    type Policy = bool;
    fn create(rank: u8) -> bool {
        R && rank & 1 != 0
    }
    fn select(reverse: bool, members: u8) -> usize {
        if reverse {
            7 - members.leading_zeros() as usize
        } else {
            members.trailing_zeros() as usize
        }
    }
}

#[derive(Clone, Copy)]
struct Level<P> {
    rank: u8,
    members: u8,
    policy: P,
}
pub(crate) struct Levels<M: Maker, const N: usize> {
    active: [Option<Level<M::Policy>>; N],
    _maker: PhantomData<M>,
}
impl<M: Maker, const N: usize> Levels<M, N> {
    pub(crate) const fn new() -> Self {
        assert!(N > 0 && N <= 8);
        Self {
            active: [None; N],
            _maker: PhantomData,
        }
    }
    // Retain the policy while a level stays occupied. Removing the last
    // member releases its slot, including on migration to flat FIFO.
    pub(crate) fn rebuild(&mut self, ranks: &[u8]) {
        assert!(ranks.len() <= N);
        for entry in &mut self.active {
            if let Some(level) = entry {
                if ranks.contains(&level.rank) {
                    level.members = 0;
                } else {
                    *entry = None;
                }
            }
        }
        for (id, &rank) in ranks.iter().enumerate() {
            let slot = self
                .active
                .iter()
                .position(|v| v.is_some_and(|l| l.rank == rank))
                .unwrap_or_else(|| self.active.iter().position(Option::is_none).unwrap());
            let level = self.active[slot].get_or_insert_with(|| Level {
                rank,
                members: 0,
                policy: M::create(rank),
            });
            level.members |= 1 << id;
        }
    }
    pub(crate) fn pick(&self) -> Option<usize> {
        let level = self.active.iter().flatten().max_by_key(|l| l.rank)?;
        let i = M::select(level.policy, level.members);
        (i < N && level.members & (1 << i) != 0).then_some(i)
    }
}

// The mask maker controls only selection *within* a priority. These
// event handlers decide whether the priority index participates at all.
pub(crate) enum Cause {
    Yield,
    Wait,
    Exit,
    Tick,
}
pub(crate) trait Successor {
    fn choose(top: Option<usize>) -> Option<usize>;
}
pub(crate) struct Ranked;
impl Successor for Ranked {
    fn choose(top: Option<usize>) -> Option<usize> {
        top
    }
}
#[cfg(any(test, feature = "wait-oldest"))]
pub(crate) struct Oldest;
#[cfg(any(test, feature = "wait-oldest"))]
impl Successor for Oldest {
    fn choose(top: Option<usize>) -> Option<usize> {
        top.map(|_| 0)
    }
}
pub(crate) struct Routes<Y, W, E, T>(PhantomData<(Y, W, E, T)>);
impl<Y: Successor, W: Successor, E: Successor, T: Successor> Routes<Y, W, E, T> {
    pub(crate) fn choose(cause: &Cause, top: Option<usize>) -> Option<usize> {
        match cause {
            Cause::Yield => Y::choose(top),
            Cause::Wait => W::choose(top),
            Cause::Exit => E::choose(top),
            Cause::Tick => T::choose(top),
        }
    }
}
