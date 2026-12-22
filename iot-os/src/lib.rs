// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "m7-meter")]
#[path = "../experiments/probes/meter.rs"]
mod meter;

use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use platform::sync::WaitQueue;

#[cfg(any(
    all(feature = "monitor", feature = "actuator"),
    all(feature = "gateway", any(feature = "monitor", feature = "actuator"))
))]
compile_error!("select exactly one IoT role per image");

#[cfg(any(
    all(feature = "monitor", not(feature = "actuator")),
    all(feature = "actuator", not(feature = "monitor"))
))]
#[path = "../runtime/adapters/events.rs"]
mod events;
#[cfg(feature = "gateway")]
#[path = "../runtime/adapters/frames.rs"]
mod gateway;
#[cfg(any(feature = "monitor", feature = "actuator", feature = "runtime"))]
#[path = "../runtime/core/registry.rs"]
mod registry;
#[cfg(all(
    feature = "udp",
    any(feature = "gateway", feature = "monitor", feature = "actuator")
))]
compile_error!("UDP gateway owns its board role");
#[cfg(feature = "udp")]
#[path = "../runtime/adapters/net/mod.rs"]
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
#[path = "../runtime/core/policies/levels.rs"]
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
#[cfg(feature = "mem-pool")]
#[path = "../runtime/core/arena.rs"]
mod arena;
#[cfg(all(
    feature = "mem-heap",
    any(feature = "heap-pages", feature = "heap-slab")
))]
compile_error!("memory backend conflicts with legacy heap");
#[path = "../runtime/core/assembly.rs"]
mod assembly;
#[cfg(feature = "buddy")]
#[path = "../runtime/core/buddy.rs"]
mod buddy;
#[path = "../runtime/core/contract.rs"]
mod contract;
#[path = "../runtime/core/dispatch.rs"]
mod dispatch;
#[cfg(feature = "flow")]
#[path = "../runtime/adapters/flow.rs"]
mod flow;
#[cfg(feature = "modular")]
#[path = "../runtime/core/engine.rs"]
mod engine;
#[cfg(feature = "runtime")]
#[path = "../runtime/core/framework/mod.rs"]
mod framework;
#[cfg(any(feature = "heap-pages", feature = "heap-slab"))]
#[path = "../runtime/platform/ostd/heap.rs"]
mod heap;
#[path = "../runtime/core/lifecycle.rs"]
mod lifecycle;
#[cfg(feature = "mem-heap")]
#[path = "../runtime/platform/ostd/memory.rs"]
mod memory;
#[path = "../runtime/platform/ostd/mod.rs"]
mod platform;
#[cfg(feature = "slice")]
#[path = "../runtime/core/policies/quantum.rs"]
mod quantum;
#[path = "../runtime/image/recipe.rs"]
mod recipe;
#[cfg(feature = "runtime")]
#[path = "../runtime/adapters/runtime.rs"]
mod runtime;
#[path = "../runtime/core/safety.rs"]
mod safety;
#[cfg(not(feature = "modular"))]
#[path = "../runtime/adapters/scheduler.rs"]
mod scheduler;
#[cfg(feature = "modular")]
#[path = "../runtime/adapters/modular.rs"]
mod scheduler;
#[cfg(any(
    feature = "monitor",
    feature = "actuator",
    feature = "gateway",
    feature = "udp"
))]
#[path = "../runtime/platform/ostd/serial.rs"]
mod serial;
#[path = "../runtime/adapters/services.rs"]
mod services;
#[cfg(not(feature = "runtime"))]
#[path = "../runtime/adapters/workloads/mod.rs"]
mod workloads;
#[cfg(all(feature = "runtime", not(feature = "assembled")))]
compile_error!("runtime requires a generated system recipe");

// OSDK discovers the kernel by scanning the crate root for this attribute.
#[ostd::main]
fn main() {
    platform::boot(scheduler::install, start_root);
}

include!("../runtime/image/entry.rs");
