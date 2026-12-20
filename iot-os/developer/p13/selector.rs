// SPDX-License-Identifier: MPL-2.0
use iot_api::{Rank, Select};
pub struct Plugin;
impl<T: Rank> Select<T> for Plugin {
    fn pick(ready: &[T]) -> Option<usize> {
        ready
            .iter()
            .enumerate()
            .min_by_key(|(_, x)| x.rank().abs_diff(2))
            .map(|(i, _)| i)
    }
}
