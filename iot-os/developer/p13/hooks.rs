// SPDX-License-Identifier: MPL-2.0
pub struct Plugin;
impl iot_api::SchedulerEventHandler for Plugin {
    const QUANTUM: u8 = 1;
    const PREEMPT_HIGHER: bool = false;
}
