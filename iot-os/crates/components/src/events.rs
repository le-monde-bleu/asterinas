// SPDX-License-Identifier: MPL-2.0
use super::Standard;

impl iot_api::EventHandler for Standard {
    fn map(value: u32) -> u32 {
        value
    }
}
