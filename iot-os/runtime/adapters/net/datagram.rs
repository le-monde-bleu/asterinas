// SPDX-License-Identifier: MPL-2.0
//! Reply-only UDP endpoint. One NIC owner and two dedicated worker threads.
//! A client sees a fixed payload and a worker index, never a destination.
use super::{
    nic::Nic,
    wire::{self, Packet},
};
use crate::{now, services};
use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use crate::platform::sync::{SpinLock, WaitQueue};

type Request = [u8; 12];
type Answer = (u8, u32, usize);
struct Lane {
    input: SpinLock<Option<(Request, usize)>>,
    result: SpinLock<Option<Answer>>,
    wake: WaitQueue,
    done: WaitQueue,
}
static LANES: [Lane; 2] = [const {
    Lane {
        input: SpinLock::new(None),
        result: SpinLock::new(None),
        wake: WaitQueue::new(),
        done: WaitQueue::new(),
    }
}; 2];
static SWITCH: AtomicUsize = AtomicUsize::new(0);

fn worker<A: iot_api::DatagramWorker>(id: usize) {
    let lane = &LANES[id];
    loop {
        let (request, start) = lane.wake.wait_until(|| lane.input.lock().take());
        let lag = now().wrapping_sub(start);
        let (code, value) = A::process(id as u8, request);
        *lane.result.lock() = Some((code, value, lag));
        lane.done.wake_one();
    }
}

fn answer(nic: &mut Nic, header: &[u8], req: &Request, id: u8, (code, value, wait): Answer) {
    let mut out = [0; 16];
    out[..8].copy_from_slice(&req[..8]);
    out[8] = code;
    out[9] = id;
    out[10..12].copy_from_slice(&(wait.min(65535) as u16).to_be_bytes());
    out[12..].copy_from_slice(&value.to_be_bytes());
    assert!(nic.send(&wire::reply(header, Some(&out))));
}

pub(crate) fn run<A: iot_api::DatagramWorker>() {
    let mut port = crate::serial::Port::bind().expect("UART");
    let mut nic = Nic::open(wire::MAC);
    for id in 0..2 {
        services::spawn(1, move || worker::<A>(id)).unwrap();
    }
    services::yield_now();
    let mut frame = [0u8; 1514];
    let mut batch = [([0u8; 42], [0u8; 12], 0usize); 4];
    let (mut used, mut total, mut busy) = (0usize, 0usize, 0usize);
    crate::platform::early_println!("IOT READY datagram");
    while !port.stopped() {
        for _ in 0..16 {
            let Some(len) = nic.recv(&mut frame) else {
                break;
            };
            let bytes = &frame[..len];
            match wire::parse(bytes) {
                Some(Packet::Arp) => assert!(nic.send(&wire::reply(bytes, None))),
                Some(Packet::Data(d)) if d.len() == 12 => {
                    let req: Request = d.try_into().unwrap();
                    if used == batch.len() {
                        busy += 1;
                        answer(&mut nic, bytes, &req, 255, (2, 0, 0));
                    } else {
                        batch[used] = (bytes[..42].try_into().unwrap(), req, now());
                        used += 1;
                    }
                }
                _ => {}
            }
        }
        if used == 0 || now().wrapping_sub(batch[0].2) < 10 {
            continue;
        }
        for (header, req, start) in &batch[..used] {
            let id = total % 2;
            let lane = &LANES[id];
            let t = crate::platform::read_tsc();
            *lane.input.lock() = Some((*req, *start));
            lane.wake.wake_one();
            let result = lane.done.wait_until(|| lane.result.lock().take());
            SWITCH.fetch_add(crate::platform::read_tsc().wrapping_sub(t) as usize, SeqCst);
            answer(&mut nic, header, req, id as u8, result);
            total += 1;
        }
        used = 0;
    }
    crate::platform::early_println!(
        "IOT DATAGRAM handled={} busy={} roundtrip_counter={}",
        total,
        busy,
        SWITCH.load(SeqCst)
    );
}
