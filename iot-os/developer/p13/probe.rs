// SPDX-License-Identifier: MPL-2.0
use core::sync::atomic::{AtomicBool, Ordering::SeqCst};
use iot_api::{EventApplication, EventContext, ThreadApplication, ThreadContext};
#[derive(Default)]
pub struct Plugin;
impl EventApplication for Plugin {
    fn init(&mut self, _: &mut dyn EventContext) {}
    fn handle(&mut self, x: u32, ctx: &mut dyn EventContext) {
        let y = ctx.service(x).unwrap_or(999);
        ctx.publish(y).unwrap();
    }
}
static SECOND: AtomicBool = AtomicBool::new(false);
impl ThreadApplication for Plugin {
    fn run(ctx: &mut dyn ThreadContext) {
        if ctx.task_label() == 1 {
            SECOND.store(true, SeqCst);
            ctx.publish(42).unwrap();
        } else {
            let t = ctx.ticks();
            while ctx.ticks().wrapping_sub(t) < 12 && !SECOND.load(SeqCst) {
                core::hint::spin_loop();
            }
            ctx.publish(u32::from(SECOND.load(SeqCst))).unwrap();
        }
    }
}
