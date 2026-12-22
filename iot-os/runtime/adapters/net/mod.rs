// SPDX-License-Identifier: MPL-2.0

#[cfg(feature = "mixed")]
mod admission;
#[cfg(feature = "mixed")]
mod mixed;
use crate::platform::nic;
#[cfg(all(not(feature="mixed"), not(feature="flow")))]
pub(crate) mod datagram;
#[cfg(feature="flow")]
#[path="flow_udp.rs"]
pub(crate) mod datagram;
#[cfg(not(any(feature = "mixed", feature = "datagram-worker")))]
use iot_apps::session as service;
#[cfg(feature = "mixed")]
pub(super) use mixed::run;
mod wire;

#[cfg(not(any(feature = "mixed", feature = "datagram-worker")))]
use wire::Packet;

#[cfg(not(any(feature = "mixed", feature = "datagram-worker")))]
use crate::{contract, now};

#[cfg(not(any(feature = "mixed", feature = "datagram-worker")))]
pub(super) fn run(mut port: crate::serial::Port, context: contract::Thread) {
    contract::blocking(context);
    let mut nic = nic::Nic::open(wire::MAC);
    let mut gateway = service::Gateway::default();
    let mut buf = [0u8; 1514];
    let mut queue = [([0u8; 42], [0u8; 12]); 4];
    let mut used = 0;
    let mut first = 0;
    let (mut rx, mut bad, mut busy, mut errors, mut peak) = (0u64, 0u64, 0u64, 0u64, 0);
    crate::platform::early_println!("IOT READY udp");
    loop {
        if port.stopped() {
            break;
        }
        // Bound polling work even on malformed traffic. Coalesce briefly to
        // make the overload policy explicit and service partial batches.
        for _ in 0..16 {
            let Some(n) = nic.recv(&mut buf) else { break };
            let frame = &buf[..n];
            rx += 1;
            let out = match wire::parse(frame) {
                Some(Packet::Arp) => wire::reply(frame, None),
                Some(Packet::Data(d)) if service::valid(d) => {
                    let req = d.try_into().unwrap();
                    if used < queue.len() {
                        if used == 0 {
                            first = now();
                        }
                        queue[used] = (frame[..42].try_into().unwrap(), req);
                        used += 1;
                        peak = peak.max(used);
                        continue;
                    }
                    busy += 1;
                    wire::reply(frame, Some(&service::status(&req, 2, gateway.applied)))
                }
                _ => {
                    bad += 1;
                    continue;
                }
            };
            errors += u64::from(!nic.send(&out));
        }
        if used > 0 && now().wrapping_sub(first) >= 10 {
            for (header, req) in &queue[..used] {
                let out = wire::reply(header, Some(&gateway.handle(*req)));
                errors += u64::from(!nic.send(&out));
            }
            used = 0;
        }
        core::hint::spin_loop();
    }
    crate::platform::early_println!(
        "IOT UDP rx={} applied={} dup={} reject={} bad={} busy={} peak={} txerr={}",
        rx,
        gateway.applied,
        gateway.duplicates,
        gateway.rejected,
        bad,
        busy,
        peak,
        errors
    );
}
