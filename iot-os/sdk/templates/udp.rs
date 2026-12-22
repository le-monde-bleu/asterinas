// SPDX-License-Identifier: MPL-2.0
pub struct Plugin;
impl iot_api::DatagramWorker for Plugin {
    fn process(_: u8, msg: [u8; 12]) -> (u8, u32) {
        if &msg[..2] != b"GW" || msg[3] != 1 {
            return (5, 0);
        }
        (0, u32::from_be_bytes([msg[8], msg[9], msg[10], msg[11]]))
    }
}
