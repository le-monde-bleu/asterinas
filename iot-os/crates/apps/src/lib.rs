// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]

//! Legacy profiles compile the same implementations as the standalone projects.
#[path = "../../../applications/monitor/app/src/lib.rs"]
mod monitor;
#[path = "../../../applications/actuator/app/src/lib.rs"]
mod actuator;
#[path = "../../../applications/gateway/app/src/lib.rs"]
mod gateway;

pub use actuator::Plugin as Actuator;
pub use gateway::Plugin as Gateway;
pub use monitor::Plugin as Monitor;

#[derive(Default)]
pub struct Echo;
impl iot_api::EventApplication for Echo {
    fn init(&mut self, _: &mut dyn iot_api::EventContext) {}
    fn handle(&mut self, value: u32, context: &mut dyn iot_api::EventContext) {
        if let Ok(result) = context.service(value) {
            let _ = context.publish(result);
        }
    }
}
impl iot_api::ThreadApplication for Echo {
    fn run(context: &mut dyn iot_api::ThreadContext) {
        if let Ok(result) = context.service(context.task_label()) {
            let _ = context.publish(result);
        }
    }
}
