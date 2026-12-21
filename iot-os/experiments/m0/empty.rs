// SPDX-License-Identifier: MPL-2.0
use iot_api::{EventApplication, EventContext};
#[derive(Default)]
pub struct Plugin;
impl EventApplication for Plugin {
    fn init(&mut self, _: &mut dyn EventContext) {}
    fn handle(&mut self, _: u32, _: &mut dyn EventContext) {}
}
