// SPDX-License-Identifier: MPL-2.0
//! Closed, single-CPU mixed-load experiment. The root fills one bounded
//! batch, then sleeps while workers drain it. No NIC access from IRQ context.
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

use iot_api::{Device, Message};
use ostd::{
    sync::{SpinLock, WaitQueue},
    task::{Task, TaskOptions},
    timer,
};

use super::{
    admission::{Queue, valid},
    nic::Nic,
    wire::{self, Packet},
};
use crate::{contract, now, recipe, serial};

const N: usize = if cfg!(feature = "dual") { 2 } else { 1 };
const SPLIT: bool = cfg!(feature = "reserved");
struct Job {
    header: [u8; 42],
    req: [u8; 12],
    at: usize,
}
type Pending = Queue<Job, SPLIT>;
static JOBS: SpinLock<Pending> = SpinLock::new(Pending::new());
static NIC: SpinLock<Option<Nic>> = SpinLock::new(None);
static COMPLETE: WaitQueue = WaitQueue::new();
static LEFT: AtomicUsize = AtomicUsize::new(0);
static SAMPLE: WaitQueue = WaitQueue::new();
static DUE: AtomicUsize = AtomicUsize::new(0);
static MISSED: AtomicUsize = AtomicUsize::new(0);
static HIST: [AtomicUsize; 65] = [const { AtomicUsize::new(0) }; 65];
static MAX: AtomicUsize = AtomicUsize::new(0);
static WORKERS: [Worker; N] = [const {
    Worker {
        start: WaitQueue::new(),
        ready: AtomicBool::new(false),
        jobs: AtomicUsize::new(0),
    }
}; N];
static VALVE: SpinLock<Option<iot_apps::Actuator>> = SpinLock::new(None);

fn sampler() {
    let mut monitor = iot_apps::Monitor::default();
    let mut dry = false;
    loop {
        let deadline = SAMPLE.wait_until(|| {
            let t = DUE.swap(0, SeqCst);
            (t != 0).then_some(t)
        });
        let lag = now().wrapping_sub(deadline);
        HIST[lag.min(64)].fetch_add(1, SeqCst);
        MAX.fetch_max(lag, SeqCst);
        dry = !dry;
        let event = monitor.handle(Message {
            kind: 3,
            value: if dry { 20 } else { 60 },
        });
        core::hint::black_box(VALVE.lock().as_mut().unwrap().handle(Message {
            kind: event,
            value: 0,
        }));
    }
}
fn send(frame: &[u8]) {
    assert!(NIC.lock().as_mut().unwrap().send(frame));
}
fn answer(job: &Job, status: u8, wait: usize, value: u32) {
    let mut p = [0; 16];
    p[..8].copy_from_slice(&job.req[..8]);
    p[8] = status;
    p[10..12].copy_from_slice(&(wait.min(65535) as u16).to_be_bytes());
    p[12..].copy_from_slice(&value.to_be_bytes());
    send(&wire::reply(&job.header, Some(&p)));
}
struct Worker {
    start: WaitQueue,
    ready: AtomicBool,
    jobs: AtomicUsize,
}
impl Worker {
    fn work(&self) {
        loop {
            self.start
                .wait_until(|| self.ready.swap(false, SeqCst).then_some(()));
            loop {
                let item = JOBS.lock().pop();
                let Some(job) = item else { break };
                let wait = now().wrapping_sub(job.at);
                let value = if job.req[3] == 4 {
                    let val = u32::from(job.req[11]);
                    VALVE.lock().as_mut().unwrap().handle(Message {
                        kind: 4,
                        value: val,
                    });
                    val
                } else {
                    // Four sensor readings per batch. Model a slow synchronous
                    // upload with two one-tick segments, excluding yield gaps.
                    let total = job.req[8..].iter().map(|&x| u32::from(x)).sum();
                    for _ in 0..2 {
                        let start = now();
                        while now() == start {
                            core::hint::spin_loop();
                        }
                        if cfg!(feature = "segmented") {
                            Task::yield_now();
                        }
                    }
                    total
                };
                answer(&job, 0, wait, value);
                self.jobs.fetch_add(1, SeqCst);
            }
            if LEFT.fetch_sub(1, SeqCst) == 1 {
                COMPLETE.wake_one();
            }
        }
    }
}

pub(crate) fn run(mut port: serial::Port, context: contract::Thread) {
    contract::blocking(context);
    let (base, _) = crate::heap::pages(true);
    *NIC.lock() = Some(Nic::open());
    *VALVE.lock() = Some(iot_apps::Actuator::default());
    TaskOptions::new(sampler)
        .data(recipe::task(9))
        .spawn()
        .unwrap();
    for w in &WORKERS {
        TaskOptions::new(move || w.work())
            .data(recipe::task(1))
            .spawn()
            .unwrap();
    }
    Task::yield_now();
    timer::register_callback_on_cpu(|| {
        let t = now();
        if t != 0 && t.is_multiple_of(5) {
            if DUE.compare_exchange(0, t, SeqCst, SeqCst).is_ok() {
                SAMPLE.wake_one();
            } else {
                MISSED.fetch_add(1, SeqCst);
            }
        }
    });
    let mut buf = [0u8; 1514];
    let (mut first, mut peak, mut busy, mut stale, mut invalid) = (0, 0, 0u64, 0u64, 0u64);
    let mut last = [0u32; 2];
    ostd::early_println!(
        "IOT MIX workers={} reserved={} segmented={} bytes={} job={}",
        N,
        SPLIT,
        cfg!(feature = "segmented"),
        size_of::<Pending>(),
        size_of::<Job>()
    );
    ostd::early_println!("IOT READY mixed");
    loop {
        if port.stopped() {
            break;
        }
        if DUE.load(SeqCst) != 0 {
            Task::yield_now();
        }
        for _ in 0..16 {
            let got = NIC.lock().as_mut().unwrap().recv(&mut buf);
            let Some(n) = got else { break };
            let frame = &buf[..n];
            match wire::parse(frame) {
                Some(Packet::Arp) => send(&wire::reply(frame, None)),
                Some(Packet::Data(d)) if valid(d) => {
                    let control = d[3] == 4;
                    let seq = u32::from_be_bytes(d[4..8].try_into().unwrap());
                    let seen = &mut last[usize::from(control)];
                    let job = Job {
                        req: d.try_into().unwrap(),
                        header: frame[..42].try_into().unwrap(),
                        at: now(),
                    };
                    if seq <= *seen {
                        stale += 1;
                        answer(&job, 1, 0, 0);
                        continue;
                    }
                    let mut q = JOBS.lock();
                    if let Err(job) = q.push(control, job) {
                        drop(q);
                        busy += 1;
                        answer(&job, 2, 0, 0);
                    } else {
                        *seen = seq;
                        if q.len == 1 {
                            first = now();
                        }
                        peak = peak.max(q.len);
                    }
                }
                _ => invalid += 1,
            }
        }
        let used = JOBS.lock().len;
        if used > 0 && now().wrapping_sub(first) >= 4 {
            let guard = ostd::task::disable_preempt();
            LEFT.store(N, SeqCst);
            for w in &WORKERS {
                w.ready.store(true, SeqCst);
                w.start.wake_one();
            }
            drop(guard);
            COMPLETE.wait_until(|| (LEFT.load(SeqCst) == 0).then_some(()));
            assert_eq!(JOBS.lock().len, 0);
        }
    }
    let (end, high) = crate::heap::pages(false);
    ostd::early_println!(
        "IOT BATCH peak={} busy={} stale={} invalid={} base={} end={} high={}",
        peak,
        busy,
        stale,
        invalid,
        base,
        end,
        high
    );
    for w in &WORKERS {
        ostd::early_println!("IOT JOBS {}", w.jobs.load(SeqCst));
    }
    let snapshot = core::array::from_fn::<_, 65, _>(|i| HIST[i].load(SeqCst));
    ostd::early_println!(
        "IOT LAG max={} missed={} hist={:?}",
        MAX.load(SeqCst),
        MISSED.load(SeqCst),
        snapshot
    );
}
