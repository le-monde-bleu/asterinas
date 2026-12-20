// SPDX-License-Identifier: MPL-2.0
use iot_api::{Rank, SchedulerEventHandler, Select};

pub struct Plugin;
impl<T: Rank> Select<T> for Plugin {
    fn pick(ready: &[T]) -> Option<usize> {
        ready
            .iter()
            .enumerate()
            .min_by_key(|(_, task)| task.rank())
            .map(|(index, _)| index)
    }
}
impl SchedulerEventHandler for Plugin {
    const PREEMPT_HIGHER: bool = true;
    const QUANTUM: u8 = 3;
}
