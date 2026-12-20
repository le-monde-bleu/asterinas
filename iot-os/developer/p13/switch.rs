// SPDX-License-Identifier: MPL-2.0
use core::sync::atomic::{AtomicU32, Ordering::SeqCst};
use iot_api::{ThreadApplication, ThreadContext};
pub struct Plugin;
static SEQ: AtomicU32 = AtomicU32::new(0);
impl ThreadApplication for Plugin {
    fn run(ctx: &mut dyn ThreadContext) {
        let second = ctx.task_label() == 1;
        let start = ctx.ticks();
        for n in 0..2048 {
            assert_eq!(SEQ.fetch_add(1, SeqCst), 2*n + u32::from(second));
            ctx.yield_now();
        }
        if !second {
            ctx.publish(SEQ.load(SeqCst)).unwrap();
            ctx.publish(ctx.ticks().wrapping_sub(start) as u32).unwrap();
        }
    }
}
