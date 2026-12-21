// SPDX-License-Identifier: MPL-2.0
//! Trusted single-CPU platform boundary. Device and allocator modules are
//! mounted by path at their existing visibility boundaries.
use core::sync::atomic::Ordering::SeqCst;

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

pub(super) fn boot() {
    startup::launch(
        ostd::cpu::num_cpus() as usize,
        crate::scheduler::install,
        start_root,
    )
    .expect("IoT requires one CPU and a root task");
}

fn start_root() -> Result<(), ()> {
    ostd::early_println!(
        "IOT INIT policy={} spawn=root",
        if cfg!(feature = "modular") {
            "modular"
        } else if cfg!(feature = "priority") {
            "priority"
        } else {
            "fifo"
        }
    );
    crate::services::spawn(0u8, crate::run).map_err(|_| ())
}

pub(crate) fn spawn(
    body: impl FnOnce() + Send + 'static,
    data: crate::recipe::Metadata,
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

pub(super) fn start_clock() {
    startup::clock(
        || register_callback_on_cpu(crate::services::tick),
        || ostd::task::scheduler::enable_preemption_on_cpu(),
    );
}

pub(super) fn arm_probe() -> usize {
    start_clock();
    let _guard = disable_local();
    let now = crate::now();
    crate::ALARM.store(now + 2, SeqCst);
    now
}
