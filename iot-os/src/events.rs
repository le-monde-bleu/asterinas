// SPDX-License-Identifier: MPL-2.0

//! One task owns both queues. Only the timer publishes asynchronously.
use alloc::collections::VecDeque;

use crate::{now, serial};

const MAGIC: u16 = 0x4657;
const DRY: u16 = 5;
const WET: u16 = 6;
const LIMIT: usize = 4;

#[derive(Clone, Copy)]
struct Event {
    kind: u16,
    value: u32,
    arrival: usize,
    slot: usize,
    #[cfg(feature = "monitor")]
    notification: bool,
}

#[derive(Default)]
struct Device {
    active: bool, // Monitor watches for wet, or Actuator has opened the valve.
    #[cfg(feature = "actuator")]
    water: u32,
}

impl Device {
    #[cfg(feature = "monitor")]
    fn handle(&mut self, e: Event) -> u16 {
        match e.kind {
            3 if !self.active && e.value < 30 => {
                self.active = true;
                DRY
            }
            3 if self.active && e.value > 50 => {
                self.active = false;
                WET
            }
            3 => 0,
            _ => u16::MAX,
        }
    }

    #[cfg(feature = "actuator")]
    fn handle(&mut self, e: Event) -> u16 {
        match e.kind {
            4 => {
                self.water = e.value;
                0
            }
            DRY if self.water == 0 => 8,
            DRY => {
                self.active = true;
                0
            }
            WET if core::mem::take(&mut self.active) => 7,
            WET => 0,
            _ => u16::MAX,
        }
    }
}

fn dispatch(queue: &mut VecDeque<Event>, urgent: &mut Option<Event>) -> Option<Event> {
    urgent.take().or_else(|| queue.pop_front())
}

pub(super) fn run(mut port: serial::Port, _context: crate::contract::Event) {
    let mut dev = Device::default();
    let mut queue = VecDeque::with_capacity(LIMIT);
    let mut urgent: Option<Event>;
    #[cfg(feature = "actuator")]
    let mut anchor = None;
    #[cfg(feature = "actuator")]
    {
        urgent = None;
        dev.water = 1;
        ostd::early_println!("IOT READY actuator");
    }
    #[cfg(feature = "monitor")]
    {
        // Inject a timer event during a synthetic long sample. A second
        // sample is already pending when control returns to the dispatcher.
        use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        static DUE: AtomicUsize = AtomicUsize::new(0);
        static POSTED: AtomicUsize = AtomicUsize::new(0);
        ostd::timer::register_callback_on_cpu(|| {
            if now() == DUE.load(SeqCst) {
                POSTED.store(now(), SeqCst);
            }
        });
        let sample = Event {
            kind: 3,
            value: 45,
            arrival: now(),
            slot: 0,
            notification: false,
        };
        queue.push_back(sample);
        let guard = ostd::irq::disable_local();
        let begin = now();
        DUE.store(begin + 2, SeqCst);
        drop(guard);
        while now() - begin < 6 {
            core::hint::spin_loop();
        }
        assert_eq!(dev.handle(sample), 0);
        let end = now();
        let arrival = POSTED.load(SeqCst);
        assert!(arrival > begin && arrival <= end);
        urgent = Some(Event {
            arrival,
            notification: true,
            ..sample
        });
        let first = dispatch(&mut queue, &mut urgent).unwrap();
        let start = now();
        assert!(first.notification);
        assert!(!dispatch(&mut queue, &mut urgent).unwrap().notification);
        ostd::early_println!(
            "IOT SAMPLE begin={} arrival={} end={} dispatch={}",
            begin,
            arrival,
            end,
            start
        );
        ostd::early_println!("IOT READY monitor");
    }
    let mut trace = [(0, 0, 0); 16];
    let mut count = 0;
    loop {
        let n = usize::from(port.read::<1>()[0]);
        if n == 0 {
            break;
        }
        if n > LIMIT {
            port.reply(b"busy");
            continue;
        }
        for slot in 0..n {
            let [a, b, c, d, e, f, g, h] = port.read();
            let kind = if u16::from_le_bytes([a, b]) == MAGIC {
                u16::from_le_bytes([c, d])
            } else {
                0
            };
            queue.push_back(Event {
                kind,
                value: u32::from_le_bytes([e, f, g, h]),
                arrival: now(),
                slot,
                #[cfg(feature = "monitor")]
                notification: false,
            });
        }
        let mut results = [0; LIMIT];
        while let Some(e) = dispatch(&mut queue, &mut urgent) {
            // Sample at a periodic dispatch boundary. A notification posted
            // during a sample precedes the next sample, never interrupts it.
            #[cfg(feature = "monitor")]
            if e.kind == 3 {
                let next = (now() / 100 + 1) * 100;
                while now() < next {
                    core::hint::spin_loop();
                }
            }
            let start = now();
            #[cfg(feature = "monitor")]
            if e.notification {
                results[e.slot] = e.kind;
                continue;
            }
            #[cfg(feature = "actuator")]
            {
                // Compare the address at the same dispatch site, never export it.
                let addr = core::ptr::from_ref(&e).addr();
                assert_eq!(*anchor.get_or_insert(addr), addr);
            }
            let result = dev.handle(e);
            #[cfg(feature = "monitor")]
            if matches!(result, DRY | WET) {
                urgent = Some(Event {
                    kind: result,
                    value: 0,
                    arrival: now(),
                    slot: e.slot,
                    notification: true,
                });
            }
            #[cfg(feature = "monitor")]
            if urgent.is_none() {
                results[e.slot] = result;
            }
            #[cfg(feature = "actuator")]
            {
                results[e.slot] = result;
            }
            if let Some(entry) = trace.get_mut(count) {
                *entry = (e.arrival, start, now());
            }
            count += 1;
        }
        for &kind in &results[..n] {
            match kind {
                0 => port.reply(&[]),
                u16::MAX => port.reply(b"bad"),
                _ => {
                    let [lo, hi] = kind.to_le_bytes();
                    port.reply(&[0x57, 0x46, lo, hi, 0, 0, 0, 0]);
                }
            }
        }
    }
    #[cfg(feature = "actuator")]
    ostd::early_println!("IOT STACK stable={}", count);
    for (arrival, start, end) in trace.into_iter().take(count) {
        ostd::early_println!("IOT EVENT {} {} {}", arrival, start, end);
    }
}
