// SPDX-License-Identifier: MPL-2.0
use core::sync::atomic::{AtomicBool, Ordering::SeqCst};
use iot_api::{ThreadApplication, ThreadContext};
pub struct Plugin;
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
            assert!(!SECOND.load(SeqCst));
            // A pending quantum is consumed at an OSTD scheduling point.
            // Both cases spawn a lower-ranked child, without a wakeup request.
            ctx.spawn(1, |_| {}).unwrap();
            ctx.publish(u32::from(SECOND.load(SeqCst))).unwrap();
        }
    }
}
