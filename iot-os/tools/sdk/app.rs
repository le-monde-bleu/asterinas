// SPDX-License-Identifier: MPL-2.0
use iot_api::{EventApplication, EventContext, ThreadApplication, ThreadContext};

#[derive(Default)]
pub struct Plugin(u32);

impl EventApplication for Plugin {
    fn init(&mut self, ctx: &mut dyn EventContext) {
        self.0 = ctx.sample().unwrap_or_default();
    }
    fn handle(&mut self, value: u32, ctx: &mut dyn EventContext) {
        self.0 += ctx.service(value).unwrap();
        ctx.publish(self.0).unwrap();
    }
}

impl ThreadApplication for Plugin {
    fn run(ctx: &mut dyn ThreadContext) {
        for value in [5, 7] {
            let result = ctx.service(value).unwrap();
            ctx.publish(result).unwrap();
            ctx.yield_now();
        }
    }
}
