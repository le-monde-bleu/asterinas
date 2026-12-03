// SPDX-License-Identifier: MPL-2.0

//! A LibOS application that echoes UDP datagrams over VirtIO.

#![no_std]
#![no_main]
#![deny(unsafe_code)]

use core::time::Duration;

use aster_libos::{
    AppExitCode, console,
    net::{Ipv4Address, Ipv4Cidr, UdpIpv4},
};
use ostd::{task, timer::Jiffies};

const ADDRESS: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
const GATEWAY: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);
const GUEST_PORT: u16 = 8000;

#[ostd::main]
fn main() {
    aster_libos::boot(app_main);
}

fn app_main() -> AppExitCode {
    let Ok(mut socket) = UdpIpv4::bind(Ipv4Cidr::new(ADDRESS, 24), GATEWAY, GUEST_PORT) else {
        let _ = console::write(b"LibOS UDP echo could not bind\r\n");
        return AppExitCode::Failure;
    };
    if console::write(b"LibOS UDP echo ready\r\n").is_err() {
        return AppExitCode::Failure;
    }

    let mut deadline = Jiffies::elapsed().as_duration() + Duration::from_secs(60);
    let mut echoed = false;
    let mut buffer = [0; 1472];
    while Jiffies::elapsed().as_duration() < deadline {
        socket.poll();
        if let Ok(Some((len, peer))) = socket.recv_from(&mut buffer) {
            if socket.send_to(&buffer[..len], peer).is_err() {
                return AppExitCode::Failure;
            }
            socket.poll();
            echoed = true;
            // Leave the socket open briefly so the peer can retry after ARP resolution.
            deadline = Jiffies::elapsed().as_duration() + Duration::from_secs(2);
        }
        task::halt_cpu();
    }

    if echoed {
        let _ = console::write(b"LibOS UDP echo finished\r\n");
        AppExitCode::Success
    } else {
        let _ = console::write(b"LibOS UDP echo timed out\r\n");
        AppExitCode::Failure
    }
}
