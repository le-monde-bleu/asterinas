// SPDX-License-Identifier: MPL-2.0
//! Single-CPU diagnostic builds only. Do not allocate or print inside measured paths.
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

static ON: AtomicBool = AtomicBool::new(false);
static TOTAL: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];
static COUNT: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];

pub(super) fn start() {
    ON.store(true, Relaxed);
}

pub(crate) fn time<T>(i: usize, f: impl FnOnce() -> T) -> T {
    if !ON.load(Relaxed) {
        return f();
    }
    let begin = crate::platform::read_tsc();
    let value = f();
    let delta = crate::platform::read_tsc().wrapping_sub(begin);
    TOTAL[i].fetch_add(delta as usize, Relaxed);
    COUNT[i].fetch_add(1, Relaxed);
    value
}

pub(super) fn report() {
    ON.store(false, Relaxed);
    let (live, peak) = crate::memory::activity();
    crate::platform::early_println!(
        "M7 pages={} peak={} records={} controller={} scheduler={}",
        live,
        peak,
        size_of::<crate::recipe::Records>(),
        size_of::<crate::recipe::Control>(),
        size_of::<crate::recipe::Scheduling>()
    );
    for (i, name) in ["enqueue", "pick", "alloc", "free", "route", "event"]
        .iter()
        .enumerate()
    {
        crate::platform::early_println!(
            "M7 op={} calls={} ticks={}",
            name,
            COUNT[i].load(Relaxed),
            TOTAL[i].load(Relaxed)
        );
    }
}
