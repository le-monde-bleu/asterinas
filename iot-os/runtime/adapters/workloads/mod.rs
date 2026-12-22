// SPDX-License-Identifier: MPL-2.0
//! Device-backed programs. Only this layer knows the board protocol.
#[allow(unused_imports)]
use crate::*;

pub(crate) fn launch() {
    #[cfg(any(
        feature = "monitor",
        feature = "actuator",
        feature = "gateway",
        feature = "udp"
    ))]
    let port = {
        let port = serial::Port::bind().expect("board conflict");
        if !PRODUCT {
            assert!(matches!(serial::Port::bind(), Err(assembly::Reject::Busy)));
        }
        crate::platform::early_println!("IOT UART exclusive");
        port
    };
    #[cfg(any(
        all(feature = "monitor", not(feature = "actuator")),
        all(feature = "actuator", not(feature = "monitor"))
    ))]
    events::run(port);
    #[cfg(feature = "gateway")]
    gateway::run(port, contract::Thread);
    #[cfg(all(feature = "udp", not(feature = "datagram-worker")))]
    net::run(port, contract::Thread);
}
