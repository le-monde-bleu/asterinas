// SPDX-License-Identifier: MPL-2.0
//! Only the endpoint owner can access headers, allocate tickets or emit replies.
use ext_flow_api::*;
use iot_api::DatagramWorker;

use super::{
    nic::Nic,
    wire::{self, Packet},
};
use crate::{
    flow::{self, Caller, Channel, Context, Inbox},
    recipe::Runner,
};

type Message = [u8; 12];
type Output = (u8, u32);
type Lane = Channel<Option<(u64, Message)>, Option<(u64, Output)>>;
static LANES: [Lane; 2] = [const { Lane::new() }; 2];

fn worker<A: DatagramWorker>(i: usize) {
    let lane = &LANES[i];
    while let Some((token, m)) = lane.take() {
        lane.complete(Some((token, A::process(i as u8, m))));
    }
    lane.complete(None);
}
struct Frame {
    header: [u8; 42],
    payload: Message,
    start: usize,
}
fn reply(nic: &mut Nic, f: Frame, lane: u8, (status, value): Output) {
    let mut out = [0; 16];
    out[..8].copy_from_slice(&f.payload[..8]);
    out[8] = status;
    out[9] = lane;
    let wait = crate::now().wrapping_sub(f.start).min(65535) as u16;
    out[10..12].copy_from_slice(&wait.to_be_bytes());
    out[12..].copy_from_slice(&value.to_be_bytes());
    assert!(nic.send(&wire::reply(&f.header, Some(&out))));
}
struct Endpoint<A> {
    nic: Nic,
    port: crate::serial::Port,
    inbox: Inbox<Frame>,
    grants: [u64; CAP],
    used: usize,
    next: usize,
    start: usize,
    ready: bool,
    stop: bool,
    handled: usize,
    busy: usize,
    cost: u64,
    marker: core::marker::PhantomData<A>,
}
impl<A: DatagramWorker> Sink for Endpoint<A> {
    fn process(&mut self, t: u64, lane: usize) -> Result<()> {
        if !self.grants[..self.next].contains(&t) {
            return Err(Error::Stale);
        }
        let f = self.inbox.consume(t, lane)?;
        let start = crate::platform::read_tsc();
        let Request::Packet(m) = flow::call(
            Caller::Endpoint,
            Context::Event,
            crate::recipe::NETWORK,
            UDP.id,
            Request::Packet(f.payload),
        )?
        else {
            return Err(Error::Signature);
        };
        let result = if Runner::WORKERS == 0 {
            A::process(lane as u8, m)
        } else {
            let (returned, r) = LANES
                .get(lane)
                .ok_or(Error::Range)?
                .exchange(Some((t, m)))
                .ok_or(Error::Stale)?;
            if t != returned {
                return Err(Error::Stale);
            }
            r
        };
        self.cost = self
            .cost
            .wrapping_add(crate::platform::read_tsc().wrapping_sub(start));
        reply(&mut self.nic, f, lane as u8, result);
        self.handled += 1;
        Ok(())
    }
}
impl<A: DatagramWorker> Driver for Endpoint<A> {
    fn poll(&mut self) -> Result<Step> {
        let mut buf = [0u8; 1514];
        loop {
            if self.ready {
                if self.next < self.used {
                    let token = self.grants[self.next];
                    self.next += 1;
                    return Ok(Step::Accept(token));
                }
                if self.stop {
                    return Ok(Step::Stop);
                }
                if self.inbox.pending() != 0 {
                    return Ok(Step::Flush);
                }
                self.used = 0;
                self.next = 0;
                self.ready = false;
            }
            if self.port.stopped() {
                self.stop = true;
                self.ready = true;
                continue;
            }
            for _ in 0..16 {
                let Some(len) = self.nic.recv(&mut buf) else {
                    break;
                };
                let bytes = &buf[..len];
                match wire::parse(bytes) {
                    Some(Packet::Arp) => assert!(self.nic.send(&wire::reply(bytes, None))),
                    Some(Packet::Data(d)) if d.len() == 12 => {
                        let f = Frame {
                            header: bytes[..42].try_into().unwrap(),
                            payload: d.try_into().unwrap(),
                            start: crate::now(),
                        };
                        if self.used == CAP {
                            self.busy += 1;
                            reply(&mut self.nic, f, 255, (2, 0));
                            continue;
                        }
                        if self.used == 0 {
                            self.start = f.start;
                        }
                        self.grants[self.used] = self.inbox.reserve(f)?;
                        self.used += 1;
                    }
                    _ => (),
                }
            }
            self.ready = self.used > 0 && crate::now().wrapping_sub(self.start) >= 10;
        }
    }
}
pub(crate) fn run<A: DatagramWorker + 'static>() {
    let mut d = Endpoint::<A> {
        nic: Nic::open(wire::MAC),
        port: crate::serial::Port::bind().unwrap(),
        inbox: Inbox::new(),
        grants: [0; CAP],
        used: 0,
        next: 0,
        start: 0,
        ready: false,
        stop: false,
        handled: 0,
        busy: 0,
        cost: 0,
        marker: core::marker::PhantomData,
    };
    let mut e = flow::start::<Runner>();
    for i in 0..Runner::WORKERS {
        crate::services::spawn(1, move || worker::<A>(i)).unwrap();
    }
    crate::services::yield_now();
    crate::platform::early_println!("IOT READY datagram");
    e.run(&mut d).unwrap();
    assert!(d.stop && e.pending() == 0 && d.inbox.pending() == 0);
    for lane in LANES.iter().take(Runner::WORKERS) {
        assert!(lane.exchange(None).is_none())
    }
    crate::services::yield_now();
    crate::platform::early_println!(
        "IOT DATAGRAM handled={} busy={} roundtrip_counter={}",
        d.handled,
        d.busy,
        d.cost
    );
    crate::platform::early_println!(
        "M6 workers={} pending=0 executor_bytes={}",
        Runner::WORKERS,
        size_of::<Runner>()
    );
}
