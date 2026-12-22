// SPDX-License-Identifier: MPL-2.0
impl iot_api::TaskAttribute for Standard {
    type Value = u8;
    fn label(value: u8) -> u32 {
        u32::from(value)
    }
}
impl iot_api::TaskInitializer for Standard {
    fn init(rank: u8) -> Result<u8, iot_api::Denied> {
        Ok(rank)
    }
}
impl iot_api::TaskFinalizer for Standard {
    fn finish(_: u8) {}
}
