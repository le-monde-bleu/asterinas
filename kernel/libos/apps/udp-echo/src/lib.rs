// SPDX-License-Identifier: MPL-2.0

//! A LibOS application that echoes UDP datagrams over VirtIO.

#![no_std]
#![no_main]
#![deny(unsafe_code)]

use core::time::Duration;

use aster_libos::{
    AppExitCode, console,
    net::{Ipv4Address, Ipv4Cidr, UdpError, UdpIpv4},
};
use ostd::timer::Jiffies;

const ADDRESS: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
const GATEWAY: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);
const GUEST_PORT: u16 = 8000;

#[cfg(feature = "multi-socket")]
mod multi;

#[ostd::main]
fn main() {
    #[cfg(feature = "multi-socket")]
    aster_libos::boot(multi::run);
    #[cfg(not(feature = "multi-socket"))]
    aster_libos::boot(app_main);
}

#[cfg(not(feature = "multi-socket"))]
fn app_main() -> AppExitCode {
    let mut socket = match UdpIpv4::bind(Ipv4Cidr::new(ADDRESS, 24), GATEWAY, GUEST_PORT) {
        Ok(socket) => socket,
        Err(UdpError::NoDevice) => {
            let _ = console::write(b"LibOS UDP echo missing VirtIO network device\r\n");
            return AppExitCode::Failure;
        }
        Err(_) => {
            let _ = console::write(b"LibOS UDP echo could not bind\r\n");
            return AppExitCode::Failure;
        }
    };
    if console::write(b"LibOS UDP echo ready\r\n").is_err() {
        return AppExitCode::Failure;
    }

    let mut deadline = Jiffies::elapsed().as_duration() + Duration::from_secs(60);
    let mut echoed = false;
    let mut buffer = [0; 1472];
    while Jiffies::elapsed().as_duration() < deadline {
        let (len, peer) = match socket.recv_from_until(&mut buffer, deadline) {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(_) => continue,
        };
        #[cfg(feature = "net-poll-metrics")]
        if let Some(token) = buffer[..len].strip_prefix(b"libos-network-poll-stats")
            && token.len() == 8
        {
            let mut reply = [0; 40];
            reply[..8].copy_from_slice(token);
            for (field, value) in reply[8..].chunks_exact_mut(8).zip(socket.poll_metrics()) {
                field.copy_from_slice(&value.to_be_bytes());
            }
            if socket.send_to(&reply, peer).is_err() {
                return AppExitCode::Failure;
            }
            continue;
        }
        if socket.send_to(&buffer[..len], peer).is_err() {
            return AppExitCode::Failure;
        }
        #[cfg(not(feature = "background-net"))]
        socket.poll();
        echoed = true;
        // Leave the socket open briefly so the peer can retry after ARP resolution.
        deadline = Jiffies::elapsed().as_duration() + Duration::from_secs(2);
    }

    if echoed {
        let _ = console::write(b"LibOS UDP echo finished\r\n");
        AppExitCode::Success
    } else {
        let _ = console::write(b"LibOS UDP echo timed out\r\n");
        AppExitCode::Failure
    }
}
