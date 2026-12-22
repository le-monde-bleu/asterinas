// SPDX-License-Identifier: MPL-2.0
impl iot_api::SchedulerEventHandler for Standard {
    const PREEMPT_HIGHER: bool = true;
    const QUANTUM: u8 = 0;
}
