// SPDX-License-Identifier: MPL-2.0

use crate::ext::Ext;

pub(super) fn get_network_timestamp<E: Ext>() -> smoltcp::time::Instant {
    let millis = E::monotonic_time().as_millis();
    smoltcp::time::Instant::from_millis(millis as i64)
}
