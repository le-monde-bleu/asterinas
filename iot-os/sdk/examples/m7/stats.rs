// SPDX-License-Identifier: MPL-2.0
use iot_api::*;
#[derive(Default)]
pub struct Plugin {
    seen: u64,
    total: u64,
}
impl EventApplication for Plugin {
    fn init(&mut self, _: &mut dyn EventContext) {}
    fn handle(&mut self, event: u32, ctx: &mut dyn EventContext) {
        assert_eq!(ctx.sample().unwrap(), event);
        self.seen += 1;
        self.total += u64::from(event);
        ctx.publish((self.total / self.seen) as u32).unwrap()
    }
}
