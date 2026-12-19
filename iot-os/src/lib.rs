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
#[cfg(all(
    feature = "udp",
    any(feature = "gateway", feature = "monitor", feature = "actuator")
))]
compile_error!("UDP gateway owns its board role");
#[cfg(feature = "udp")]
mod net;
#[cfg(all(feature = "priority", feature = "slice"))]
compile_error!("time slicing requires FIFO");
#[cfg(all(feature = "single", not(feature = "gateway")))]
compile_error!("single requires gateway");
#[cfg(all(feature = "reverse", not(feature = "gateway")))]
compile_error!("reverse requires gateway");
#[cfg(all(
    any(feature = "exit-fifo", feature = "passive"),
    not(feature = "priority")
))]
compile_error!("priority hooks require priority");
#[cfg(all(feature = "heap-pages", feature = "heap-slab"))]
compile_error!("select only one global heap");
#[cfg(all(
    feature = "heap-check",
    not(any(feature = "heap-pages", feature = "heap-slab"))
))]
compile_error!("heap-check requires a custom heap");
mod assembly;
mod contract;
#[cfg(any(feature = "heap-pages", feature = "heap-slab"))]
mod heap;
mod recipe;
mod safety;
mod scheduler;
#[cfg(any(
    feature = "monitor",
    feature = "actuator",
    feature = "gateway",
    feature = "udp"
))]
mod serial;

static TICKS: AtomicUsize = AtomicUsize::new(0);
fn now() -> usize {
    TICKS.load(SeqCst)
}

#[ostd::main]
fn main() {
    assert_eq!(ostd::cpu::num_cpus(), 1);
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
        .data(recipe::task(0u8))
        .spawn()
        .expect("start IoT task");
}

fn run() {
    #[cfg(all(
        feature = "heap-check",
        any(feature = "heap-pages", feature = "heap-slab")
    ))]
    heap::verify();
    static ORDER: AtomicUsize = AtomicUsize::new(0);
    for (id, rank) in [(1, 1u8), (2, 3), (3, 2)] {
        TaskOptions::new(move || ORDER.store(10 * ORDER.load(SeqCst) + id, SeqCst))
            .data(recipe::task(rank))
            .spawn()
            .unwrap();
    }
    scheduler::migration_probe();
    Task::yield_now();
    let order = ORDER.load(SeqCst);
    ostd::early_println!("IOT ORDER {}", order);
    assert_eq!(
        order,
        if cfg!(feature = "exit-fifo") {
            213
        } else if cfg!(feature = "priority") {
            231
        } else {
            123
        }
    );
    ORDER.store(0, SeqCst);
    for (id, rank) in [(4, 1u8), (5, 2)] {
        TaskOptions::new(move || ORDER.store(10 * ORDER.load(SeqCst) + id, SeqCst))
            .data(recipe::task(rank))
            .spawn()
            .unwrap();
    }
    scheduler::switch(!cfg!(feature = "priority"));
    Task::yield_now();
    scheduler::switch(cfg!(feature = "priority"));
    let migrated = ORDER.load(SeqCst);
    assert_eq!(migrated, if cfg!(feature = "priority") { 45 } else { 54 });
    ostd::early_println!("IOT MIGRATED {}", migrated);
    probe();
    #[cfg(feature = "counted")]
    {
        let count = scheduler::dispatches();
        assert!(count >= 3);
        ostd::early_println!(
            "IOT DISPATCH root={} metadata={}",
            count,
            size_of::<recipe::Metadata>()
        );
    }
    safety::verify();
    ostd::early_println!("IOT SAFE pool=256 stale=reject device=reject rollback=ok");
    #[cfg(feature = "slice")]
    {
        scheduler::enable_slice(contract::bind(
            contract::RoundRobin,
            contract::Timer::observed(now()).expect("timer unavailable"),
        ));
        TaskOptions::new(|| {})
            .data(recipe::task(1))
            .spawn()
            .unwrap();
        let start = now();
        while now() - start < 4 {
            core::hint::spin_loop();
        }
        Task::yield_now();
        let requests = scheduler::slice_requests();
        assert!(requests > 0);
        ostd::early_println!("IOT SLICE requests={}", requests);
    }
    #[cfg(any(
        feature = "monitor",
        feature = "actuator",
        feature = "gateway",
        feature = "udp"
    ))]
    let port = {
        let port = serial::Port::bind().expect("board conflict");
        assert!(matches!(serial::Port::bind(), Err(assembly::Reject::Busy)));
        ostd::early_println!("IOT UART exclusive");
        port
    };
    #[cfg(any(
        all(feature = "monitor", not(feature = "actuator")),
        all(feature = "actuator", not(feature = "monitor"))
    ))]
    events::run(port, contract::Event);
    #[cfg(feature = "gateway")]
    gateway::run(port, contract::Thread);
    #[cfg(feature = "udp")]
    net::run(port, contract::Thread);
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
        contract::blocking(contract::Thread);
        WAIT.wait_until(|| (ARRIVAL.load(SeqCst) != 0).then_some(()));
        START.store(now(), SeqCst);
    })
    .data(recipe::task(9u8))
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
