// SPDX-License-Identifier: MPL-2.0
pub struct Plugin;
impl<T: iot_api::Rank> iot_api::Select<T> for Plugin {
    fn pick(ready: &[T]) -> Option<usize> {
        (!ready.is_empty()).then_some(0)
    }
}
