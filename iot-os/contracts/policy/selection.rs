// SPDX-License-Identifier: MPL-2.0
pub trait FreeRegions {
    fn fits(&self, offset: usize, layout: Layout) -> bool;
}

/// Value-only view. Implementations must not retain references to kernel state.
pub trait Rank {
    fn rank(&self) -> u8;
}

impl Rank for u8 {
    fn rank(&self) -> u8 {
        *self
    }
}

pub trait Select<A> {
    fn pick(ready: &[A]) -> Option<usize>;
}

pub trait Request<A> {
    fn request(current: &A, incoming: &A) -> bool;
}

pub trait Placement {
    fn propose(view: &impl FreeRegions, layout: Layout) -> Option<usize>;
}

/// Two stages compose only when their payload types agree.
pub trait Stage<Input> {
    type Output;
    fn apply(&mut self, input: Input) -> Self::Output;
}

/// Global allocator policies are compile-time values. A callback here could
/// recursively allocate before the first task exists or under the bank lock.
pub trait SlabLimit {
    const MAX: usize;
}

pub trait PartialOrder {
    const OLDEST_FIRST: bool;
}

pub trait Reclaim {
    const KEEP_ONE: bool;
}

