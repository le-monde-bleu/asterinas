// SPDX-License-Identifier: MPL-2.0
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

