// SPDX-License-Identifier: MPL-2.0
impl iot_api::ServiceRoutine for Standard {
    fn call(value: u32) -> Result<u32, iot_api::Denied> {
        Ok(value)
    }
}
impl iot_api::ServiceInjector for Standard {
    fn enter(_: u16) {}
    fn leave(_: u16) {}
}
