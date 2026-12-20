// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use ostd::{
    power::{ExitCode, poweroff},
    sync::WaitQueue,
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
#[cfg(any(feature = "monitor", feature = "actuator"))]
mod registry;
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
#[cfg(all(feature = "levels", feature = "exit-fifo"))]
compile_error!("levels owns exit selection");
#[cfg(all(
    feature = "thread-events",
    not(any(feature = "monitor", feature = "actuator"))
))]
compile_error!("thread-events requires event role");
#[cfg(feature = "levels")]
mod levels;
#[cfg(any(
    all(
        feature = "buddy",
        any(feature = "reverse", feature = "best-fit", feature = "worst-fit")
    ),
    all(feature = "best-fit", feature = "worst-fit"),
    all(feature = "reverse", any(feature = "best-fit", feature = "worst-fit"))
))]
compile_error!("select one placement");
mod assembly;
#[cfg(feature = "buddy")]
mod buddy;
mod contract;
mod dispatch;
#[cfg(any(feature = "heap-pages", feature = "heap-slab"))]
mod heap;
mod lifecycle;
#[cfg(feature = "slice")]
mod quantum;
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
mod services;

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
    services::spawn(0u8, run).expect("start IoT task");
}

fn run() {
    #[cfg(all(
        feature = "heap-check",
        any(feature = "heap-pages", feature = "heap-slab")
    ))]
    heap::verify();
    static ORDER: AtomicUsize = AtomicUsize::new(0);
    for (id, rank) in [(1, 1u8), (2, 3), (3, 2)] {
        services::spawn(rank, move || {
            ORDER.store(10 * ORDER.load(SeqCst) + id, SeqCst)
        })
        .unwrap();
    }
    scheduler::migration_probe();
    services::yield_now();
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
        services::spawn(rank, move || {
            ORDER.store(10 * ORDER.load(SeqCst) + id, SeqCst)
        })
        .unwrap();
    }
    scheduler::switch(!cfg!(feature = "priority"));
    services::yield_now();
    scheduler::switch(cfg!(feature = "priority"));
    let migrated = ORDER.load(SeqCst);
    assert_eq!(migrated, if cfg!(feature = "priority") { 45 } else { 54 });
    ostd::early_println!("IOT MIGRATED {}", migrated);
    probe();
    services::verify();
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
    #[cfg(feature = "levels")]
    {
        ORDER.store(0, SeqCst);
        let guard = ostd::task::disable_preempt();
        for (id, rank) in [(1, 3), (2, 3), (3, 2)] {
            services::spawn(rank, move || {
                ORDER.store(10 * ORDER.load(SeqCst) + id, SeqCst)
            })
            .unwrap();
        }
        let last = scheduler::last_ready();
        assert_eq!(scheduler::change(Some(last), 255), Ok(2));
        assert_eq!(scheduler::change(None, 1), Ok(0));
        assert_eq!(scheduler::change(None, 0), Ok(1));
        drop(guard);
        services::yield_now();
        assert!(matches!(
            scheduler::change(Some(last), 1),
            Err(assembly::Reject::Stale)
        ));
        let tie = ORDER.load(SeqCst);
        assert_eq!(tie, if cfg!(feature = "parity") { 321 } else { 312 });
        ostd::early_println!("IOT LEVELS tie={}", tie);
    }
    safety::verify();
    ostd::early_println!("IOT SAFE pool=256 stale=reject device=reject rollback=ok");
    #[cfg(feature = "slice")]
    {
        scheduler::enable_slice(contract::bind(
            contract::RoundRobin,
            contract::Timer::observed(now()).expect("timer unavailable"),
        ));
        services::spawn(1, || {}).unwrap();
        let start = now();
        while now() - start < 4 {
            core::hint::spin_loop();
        }
        services::yield_now();
        let requests = scheduler::slice_requests();
        assert!(requests > 0);
        ostd::early_println!("IOT SLICE requests={}", requests);
        #[cfg(feature = "quantum3")]
        ostd::early_println!("IOT QUANTUM ticks=3");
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
    events::run(port);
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
    static START: AtomicUsize = AtomicUsize::new(0);
    services::spawn(9u8, || {
        contract::blocking(contract::Thread);
        WAIT.wait_until(|| (ARRIVAL.load(SeqCst) != 0).then_some(()));
        START.store(now(), SeqCst);
    })
    .unwrap();
    services::yield_now();
    timer::register_callback_on_cpu(services::tick);
    ostd::task::scheduler::enable_preemption_on_cpu();
    let guard = ostd::irq::disable_local();
    let t = now();
    ALARM.store(t + 2, SeqCst);
    drop(guard);
    while now() - t < 8 {
        core::hint::spin_loop();
    }
    let before = START.load(SeqCst) != 0;
    services::yield_now();
    assert_ne!(START.load(SeqCst), 0);
    ostd::early_println!(
        "IOT IRQ arrival={} start={} before_yield={}",
        ARRIVAL.load(SeqCst),
        START.load(SeqCst),
        before
    );
}

static WAIT: WaitQueue = WaitQueue::new();
static ALARM: AtomicUsize = AtomicUsize::new(0);
static ARRIVAL: AtomicUsize = AtomicUsize::new(0);
fn on_tick() {
    let t = TICKS.fetch_add(1, SeqCst) + 1;
    if t == ALARM.load(SeqCst) {
        ARRIVAL.store(t, SeqCst);
        WAIT.wake_one();
    }
}
