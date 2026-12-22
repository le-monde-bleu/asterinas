// SPDX-License-Identifier: MPL-2.0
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

