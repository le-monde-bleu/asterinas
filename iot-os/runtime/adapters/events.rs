// SPDX-License-Identifier: MPL-2.0

//! One task owns both queues. Only the timer publishes asynchronously.
use alloc::collections::VecDeque;

#[cfg(feature = "monitor")]
use iot_api::{DRY, WET};
use iot_api::{Message, Stage};

use crate::{
    now,
    recipe::{Service, Wire},
    serial,
};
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

impl Event {
    fn message(self) -> Message {
        Message {
            kind: self.kind,
            value: self.value,
        }
    }
}

fn dispatch(queue: &mut VecDeque<Event>, urgent: &mut Option<Event>) -> Option<Event> {
    urgent.take().or_else(|| queue.pop_front())
}

type Table = crate::registry::Registry<Service, Message, u16, 7>;
fn table() -> Table {
    let mut t = Table::new(Service::default());
    #[cfg(feature = "monitor")]
    let ids = [3];
    #[cfg(feature = "actuator")]
    let ids = [4, 5, 6];
    for id in ids {
        t.register(id, Service::apply).unwrap();
    }
    // Replace and restore at an event boundary, before publishing READY.
    if crate::PRODUCT {
        return t;
    }
    let id = ids[0];
    let original = t.replace(id, |_, _| 1234).unwrap();
    assert_eq!(
        t.invoke(
            id,
            Message {
                kind: id as u16,
                value: 0
            }
        ),
        Ok(1234)
    );
    t.remove(id).unwrap();
    t.register(id, original).unwrap();
    crate::platform::early_println!("IOT REGISTRY replace=ok restore=ok");
    t
}
fn execute(t: &mut Table, m: Message, _: crate::contract::Event) -> u16 {
    t.invoke(usize::from(m.kind), m).unwrap_or(u16::MAX)
}

#[cfg(feature = "thread-events")]
mod worker {
    use super::{Message, execute, table};
    use crate::{
        contract::{self, Thread},
        platform::sync::{SpinLock, WaitQueue},
    };
    static IN: SpinLock<Option<Message>> = SpinLock::new(None);
    static OUT: SpinLock<Option<u16>> = SpinLock::new(None);
    static READY: WaitQueue = WaitQueue::new();
    static DONE: WaitQueue = WaitQueue::new();
    pub(super) fn start(context: Thread) -> impl FnMut(Message) -> u16 {
        contract::blocking(context);
        let mut t = table();
        crate::services::spawn(2, move || {
            loop {
                let m = READY.wait_until(|| IN.lock().take());
                let answer = execute(&mut t, m, contract::Event);
                assert!(OUT.lock().replace(answer).is_none());
                DONE.wake_one();
            }
        })
        .unwrap();
        crate::services::yield_now();
        crate::platform::early_println!("IOT EXEC worker");
        |m| {
            assert!(IN.lock().replace(m).is_none());
            READY.wake_one();
            DONE.wait_until(|| OUT.lock().take())
        }
    }
}
pub(super) fn run(mut port: serial::Port) {
    #[cfg(feature = "thread-events")]
    let mut invoke = worker::start(crate::contract::Thread);
    #[cfg(not(feature = "thread-events"))]
    let mut invoke = {
        let mut t = table();
        crate::platform::early_println!("IOT EXEC inline");
        move |m| execute(&mut t, m, crate::contract::Event)
    };
    let mut wire = Wire::default();
    let mut queue = VecDeque::with_capacity(LIMIT);
    let mut urgent: Option<Event>;
    #[cfg(feature = "actuator")]
    let mut anchor = None;
    #[cfg(feature = "actuator")]
    {
        urgent = None;
        crate::platform::early_println!("IOT READY actuator");
    }
    #[cfg(feature = "monitor")]
    {
        if crate::PRODUCT {
            urgent = None;
        } else {
            // Inject a timer event during a synthetic long sample. A second
            // sample is already pending when control returns to the dispatcher.
            use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};
            static DUE: AtomicUsize = AtomicUsize::new(0);
            static POSTED: AtomicUsize = AtomicUsize::new(0);
            crate::platform::register_callback_on_cpu(|| {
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
            let guard = crate::platform::disable_local();
            let begin = now();
            DUE.store(begin + 2, SeqCst);
            drop(guard);
            while now() - begin < 6 {
                core::hint::spin_loop();
            }
            assert_eq!(invoke(sample.message()), 0);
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
            crate::platform::early_println!(
                "IOT SAMPLE begin={} arrival={} end={} dispatch={}",
                begin,
                arrival,
                end,
                start
            );
        }
        crate::platform::early_println!("IOT READY monitor");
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
            let Message { kind, value } = wire.apply(port.read());
            queue.push_back(Event {
                kind,
                value,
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
            if !crate::PRODUCT {
                // Compare the address at the same dispatch site, never export it.
                let addr = core::ptr::from_ref(&e).addr();
                assert_eq!(*anchor.get_or_insert(addr), addr);
            }
            let result = invoke(e.message());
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
            if !crate::PRODUCT
                && let Some(entry) = trace.get_mut(count)
            {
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
    if crate::PRODUCT {
        return;
    }
    #[cfg(feature = "actuator")]
    crate::platform::early_println!("IOT STACK stable={}", count);
    for (arrival, start, end) in trace.into_iter().take(count) {
        crate::platform::early_println!("IOT EVENT {} {} {}", arrival, start, end);
    }
}
