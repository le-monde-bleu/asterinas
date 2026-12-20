// SPDX-License-Identifier: MPL-2.0
use iot_api::{Denied, ServiceRoutine};
pub struct Plugin;
impl ServiceRoutine for Plugin {
    fn call(input: u32) -> Result<u32, Denied> {
        if input > 15 {
            Err(Denied)
        } else {
            Ok(input)
        }
    }
}
