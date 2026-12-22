// SPDX-License-Identifier: MPL-2.0
impl iot_api::AdmissionPolicy for Standard {
    fn accept(used: usize, capacity: usize) -> bool {
        used < capacity
    }
}
