// SPDX-License-Identifier: MPL-2.0
/// Reply-only service. Status 2 and lane 255 are reserved for admission failure.
pub trait DatagramWorker {
    fn process(lane: u8, request: [u8; 12]) -> (u8, u32);
}
