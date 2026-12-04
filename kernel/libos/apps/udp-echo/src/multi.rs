// SPDX-License-Identifier: MPL-2.0

use super::{
    ADDRESS, AppExitCode, Duration, GATEWAY, GUEST_PORT, Ipv4Cidr, Jiffies, UdpIpv4, console,
};

pub(super) fn run() -> AppExitCode {
    let cidr = Ipv4Cidr::new(ADDRESS, 24);
    let Ok(first) = UdpIpv4::bind(cidr, GATEWAY, GUEST_PORT) else {
        return AppExitCode::Failure;
    };
    let Ok(second) = UdpIpv4::bind(cidr, GATEWAY, GUEST_PORT + 1) else {
        return AppExitCode::Failure;
    };
    let mut sockets = [first, second];
    let timeout = Jiffies::elapsed().as_duration() + Duration::from_millis(100);
    if UdpIpv4::wait_readable_until([&sockets[0], &sockets[1]], timeout) != [false; 2] {
        return AppExitCode::Failure;
    }
    if console::write(b"LibOS UDP multi-socket ready after timeout\r\n").is_err() {
        return AppExitCode::Failure;
    }

    let mut echoed = [false; 2];
    let mut buffer = [0; 1472];
    let mut deadline = Jiffies::elapsed().as_duration() + Duration::from_secs(60);
    loop {
        let readable = UdpIpv4::wait_readable_until([&sockets[0], &sockets[1]], deadline);
        if readable == [false; 2] {
            break;
        }
        for (index, socket) in sockets.iter_mut().enumerate() {
            if !readable[index] {
                continue;
            }
            if let Ok(Some((len, peer))) = socket.recv_from(&mut buffer) {
                if socket.send_to(&buffer[..len], peer).is_err() {
                    return AppExitCode::Failure;
                }
                echoed[index] = true;
            }
        }
        if echoed == [true; 2] {
            deadline = Jiffies::elapsed().as_duration() + Duration::from_secs(2);
        }
    }
    if echoed == [true; 2] {
        let _ = console::write(b"LibOS UDP multi-socket finished\r\n");
        AppExitCode::Success
    } else {
        AppExitCode::Failure
    }
}
