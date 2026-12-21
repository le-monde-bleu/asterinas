// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]

//! Value-only messages and read-only policy inputs. No authority is exported.
use core::alloc::Layout;

pub const DRY: u16 = 5;
pub const WET: u16 = 6;

#[derive(Clone, Copy)]
pub struct Message {
    pub kind: u16,
    pub value: u32,
}

pub trait Device {
    fn handle(&mut self, message: Message) -> u16;
}

pub type Frame = [u8; 32];
pub type Payload = [u8; 4];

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

/// Extension code only sees temporary borrows of authority-specific views.
pub trait EventContext {
    fn task_label(&self) -> u32;
    fn ticks(&self) -> usize;
    fn service(&mut self, value: u32) -> Result<u32, Denied>;
    fn publish(&mut self, value: u32) -> Result<(), Denied>;
    fn sample(&self) -> Result<u32, Denied>;
}
pub trait ThreadContext: EventContext {
    fn yield_now(&self);
    /// Request another task. Only the core allocates a slot and publishes it.
    fn spawn(&mut self, rank: u8, body: fn(&mut dyn ThreadContext)) -> Result<(), Denied>;
}
#[derive(Debug, Clone, Copy)]
pub struct Denied;

pub trait EventApplication: Default {
    fn init(&mut self, context: &mut dyn EventContext);
    fn handle(&mut self, event: u32, context: &mut dyn EventContext);
}
pub trait ThreadApplication {
    fn run(context: &mut dyn ThreadContext);
}

pub trait TaskAttribute {
    fn label(value: Self::Value) -> u32;
    type Value: Copy + Send + Sync + 'static;
}
pub trait TaskInitializer: TaskAttribute {
    fn init(rank: u8) -> Result<Self::Value, Denied>;
}
pub trait TaskFinalizer: TaskAttribute {
    fn finish(value: Self::Value);
}

pub trait SchedulerEventHandler {
    const PREEMPT_HIGHER: bool;
    /// Zero disables round robin.
    const QUANTUM: u8;
}
pub trait ServiceRoutine {
    fn call(input: u32) -> Result<u32, Denied>;
}
pub trait ServiceInjector {
    fn enter(id: u16);
    fn leave(id: u16);
}
pub trait EventHandler {
    fn map(input: u32) -> u32;
}
pub trait AdmissionPolicy {
    fn accept(used: usize, capacity: usize) -> bool;
}

/// Reply-only service. Status 2 and lane 255 are reserved for admission failure.
pub trait DatagramWorker {
    fn process(lane: u8, request: [u8; 12]) -> (u8, u32);
}
