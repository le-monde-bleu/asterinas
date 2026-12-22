// SPDX-License-Identifier: MPL-2.0
use iot_api::{EventApplication, EventContext};

#[derive(Default)]
pub struct Plugin;
impl EventApplication for Plugin {
    fn init(&mut self, _: &mut dyn EventContext) {}
    fn handle(&mut self, input: u32, ctx: &mut dyn EventContext) {
        if let Ok(value) = ctx.service(input) {
            let _ = ctx.publish(value);
        }
    }
}
