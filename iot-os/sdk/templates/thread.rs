// SPDX-License-Identifier: MPL-2.0
use iot_api::{ThreadApplication, ThreadContext};

pub struct Plugin;
impl ThreadApplication for Plugin {
    fn run(ctx: &mut dyn ThreadContext) {
        for value in [5, 7] {
            if ctx.publish(value).is_err() {
                return;
            }
            ctx.yield_now();
        }
    }
}
