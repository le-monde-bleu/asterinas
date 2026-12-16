// SPDX-License-Identifier: MPL-2.0

//! Native LibOS adapter for the simulated action protocol.

#![no_std]
#![no_main]
#![deny(unsafe_code)]

use core::time::Duration;

use aster_action_arbiter::{
    Arbiter,
    wire::{self, Message},
};
use aster_libos::{
    AppExitCode, console,
    net::{IpEndpoint, Ipv4Address, Ipv4Cidr, UdpError, UdpIpv4},
    time,
};

const ADDRESS: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
const GATEWAY: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);
const CYCLE_PORT: u16 = 8000;
const CANDIDATE_PORT: u16 = 8001;
const RECEIVE_BUDGET: usize = 8;

#[ostd::main]
fn main() {
    aster_libos::boot(run);
}

fn run() -> AppExitCode {
    let cidr = Ipv4Cidr::new(ADDRESS, 24);
    let (Ok(mut execution), Ok(mut policy)) = (
        UdpIpv4::bind(cidr, GATEWAY, CYCLE_PORT),
        UdpIpv4::bind(cidr, GATEWAY, CANDIDATE_PORT),
    ) else {
        let _ = console::write(b"action arbiter: failed to bind VirtIO UDP sockets\r\n");
        return AppExitCode::Failure;
    };
    let _ = console::write(b"action arbiter: waiting for simulated execution cycles\r\n");
    let mut arbiter = Arbiter::default();
    let mut receipts = aster_action_arbiter::ReceiptTracker::default();
    let mut execution_peer = None;
    loop {
        let wait_until = time::monotonic() + Duration::from_millis(20);
        UdpIpv4::wait_readable_until([&execution, &policy], wait_until);

        let mut reply = None;
        receive(&mut execution, |socket, message, peer| {
            if execution_peer.is_some_and(|expected| expected != peer) {
                return;
            }
            match message {
                Message::Cycle(cycle) if arbiter.observe(cycle) => {
                    execution_peer = Some(peer);
                    if let Some(command) = receipts.query(cycle) {
                        let packet = wire::encode(Message::Query(command));
                        let _ = socket.send_to(packet.as_bytes(), peer);
                    }
                }
                Message::Applied(receipt) if execution_peer == Some(peer) => {
                    receipts.confirm(receipt);
                }
                Message::Cancel(cycle) => {
                    if let Some(authority) = arbiter.cancel(cycle) {
                        execution_peer = Some(peer);
                        reply = Some((peer, authority));
                    }
                }
                _ => {}
            }
        });
        if let Some((peer, authority)) = reply {
            let packet = wire::encode(Message::CancelAck(authority));
            let _ = execution.send_to(packet.as_bytes(), peer);
        }
        receive(&mut policy, |_, message, _| {
            if let Message::Candidate(candidate) = message {
                let _ = arbiter.propose(candidate);
            }
        });

        if let (Some(peer), Some(command)) = (execution_peer, arbiter.take_command()) {
            receipts.track(command);
            let packet = wire::encode(Message::Command(command));
            // A missed datagram is handled by the execution-side watchdog.
            let _ = execution.send_to(packet.as_bytes(), peer);
        }
    }
}

fn receive(socket: &mut UdpIpv4, mut on_message_fn: impl FnMut(&mut UdpIpv4, Message, IpEndpoint)) {
    let mut bytes = [0; wire::MAX_PACKET_BYTES];
    for _ in 0..RECEIVE_BUDGET {
        match socket.recv_from(&mut bytes) {
            Ok(Some((len, peer))) => {
                if let Some(message) = wire::decode(&bytes[..len]) {
                    on_message_fn(socket, message, peer);
                }
            }
            Err(UdpError::ReceiveBufferTooSmall) => continue,
            Ok(None) | Err(_) => break,
        }
    }
}
