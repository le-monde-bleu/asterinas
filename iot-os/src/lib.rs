// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use ostd::{
    power::{ExitCode, poweroff},
    sync::WaitQueue,
    task::{Task, TaskOptions},
    timer,
};

#[cfg(any(
    all(feature = "monitor", feature = "actuator"),
    all(feature = "gateway", any(feature = "monitor", feature = "actuator"))
))]
compile_error!("select exactly one IoT role per image");

#[cfg(any(
    all(feature = "monitor", not(feature = "actuator")),
    all(feature = "actuator", not(feature = "monitor"))
))]
mod events;
#[cfg(feature = "gateway")]
mod gateway;
#[cfg(feature = "priority")]
mod scheduler;
#[cfg(any(feature = "monitor", feature = "actuator", feature = "gateway"))]
mod serial;

static TICKS: AtomicUsize = AtomicUsize::new(0);
fn now() -> usize {
    TICKS.load(SeqCst)
}

#[ostd::main]
fn main() {
    assert_eq!(ostd::cpu::num_cpus(), 1);
    #[cfg(feature = "priority")]
    scheduler::install();
    ostd::early_println!(
        "IOT INIT policy={} spawn=root",
        if cfg!(feature = "priority") {
            "priority"
        } else {
            "fifo"
        }
    );
    TaskOptions::new(run)
        .data(0u8)
        .spawn()
        .expect("start IoT task");
}

fn run() {
    static ORDER: AtomicUsize = AtomicUsize::new(0);
    for (id, rank) in [(1, 1u8), (2, 3), (3, 2)] {
        TaskOptions::new(move || ORDER.store(10 * ORDER.load(SeqCst) + id, SeqCst))
            .data(rank)
            .spawn()
            .unwrap();
    }
    Task::yield_now();
    let order = ORDER.load(SeqCst);
    ostd::early_println!("IOT ORDER {}", order);
    assert_eq!(order, if cfg!(feature = "priority") { 231 } else { 123 });
    probe();
    #[cfg(any(
        all(feature = "monitor", not(feature = "actuator")),
        all(feature = "actuator", not(feature = "monitor"))
    ))]
    events::run();
    #[cfg(feature = "gateway")]
    gateway::run();
    ostd::early_println!("IOT DONE");
    poweroff(ExitCode::Success);
}

// The only work between arming and the explicit yield is atomic polling.
// Console locks inside this interval could introduce a scheduling point.
fn probe() {
    static WAIT: WaitQueue = WaitQueue::new();
    static ALARM: AtomicUsize = AtomicUsize::new(0);
    static ARRIVAL: AtomicUsize = AtomicUsize::new(0);
    static START: AtomicUsize = AtomicUsize::new(0);
    TaskOptions::new(|| {
        WAIT.wait_until(|| (ARRIVAL.load(SeqCst) != 0).then_some(()));
        START.store(now(), SeqCst);
    })
    .data(9u8)
    .spawn()
    .unwrap();
    Task::yield_now();
    timer::register_callback_on_cpu(|| {
        let t = TICKS.fetch_add(1, SeqCst) + 1;
        if t == ALARM.load(SeqCst) {
            ARRIVAL.store(t, SeqCst);
            WAIT.wake_one();
        }
    });
    ostd::task::scheduler::enable_preemption_on_cpu();
    let guard = ostd::irq::disable_local();
    let t = now();
    ALARM.store(t + 2, SeqCst);
    drop(guard);
    while now() - t < 8 {
        core::hint::spin_loop();
    }
    let before = START.load(SeqCst) != 0;
    Task::yield_now();
    assert_ne!(START.load(SeqCst), 0);
    ostd::early_println!(
        "IOT IRQ arrival={} start={} before_yield={}",
        ARRIVAL.load(SeqCst),
        START.load(SeqCst),
        before
    );
}
