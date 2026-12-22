// SPDX-License-Identifier: MPL-2.0
//! Trusted single-CPU platform boundary. Device and allocator modules are
//! mounted by path at their existing visibility boundaries.

#[allow(unused_imports)]
pub(crate) use ostd::{
    arch::read_tsc,
    cpu::CpuId,
    early_println,
    irq::disable_local,
    sync::{self, SpinLock},
    task::{
        Task, disable_preempt,
        scheduler::{EnqueueFlags, LocalRunQueue, Scheduler, UpdateFlags, inject_scheduler},
    },
    timer::register_callback_on_cpu,
};

#[path = "../startup.rs"]
mod startup;
#[cfg(feature = "flow")]
pub(crate) mod channel;
#[cfg(feature = "udp")]
pub(crate) mod nic;

pub(super) fn boot(install: fn(), start_root: fn() -> Result<(), ()>) {
    startup::launch(ostd::cpu::num_cpus() as usize, install, start_root)
        .expect("IoT requires one CPU and a root task");
}

pub(crate) fn spawn(
    body: impl FnOnce() + Send + 'static,
    data: impl core::any::Any + Send + Sync,
) -> Result<(), ()> {
    ostd::task::TaskOptions::new(body)
        .data(data)
        .spawn()
        .map(|_| ())
        .map_err(|_| ())
}

pub(crate) fn yield_now() {
    Task::yield_now()
}

pub(super) fn finish() -> ! {
    ostd::power::poweroff(ostd::power::ExitCode::Success)
}

// Preserve the zero-sized function item through OSTD's Box::new(func).
pub(super) fn start_clock(tick: impl Fn() + Sync + Send + 'static) {
    startup::clock(
        || register_callback_on_cpu(tick),
        || ostd::task::scheduler::enable_preemption_on_cpu(),
    );
}
