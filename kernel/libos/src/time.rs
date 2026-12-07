// SPDX-License-Identifier: MPL-2.0

//! Monotonic time for native LibOS applications and services.

use core::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use ostd::arch::{read_tsc, tsc_freq};

static BOOT_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(super) fn init() {
    BOOT_COUNTER.store(read_tsc(), Ordering::Relaxed);
}

/// Returns the elapsed time since LibOS boot began.
///
/// Call after LibOS starts the application. Native network deadlines use
/// this clock. It advances even when the guest misses timer interrupts.
pub fn monotonic() -> Duration {
    let elapsed = read_tsc().wrapping_sub(BOOT_COUNTER.load(Ordering::Relaxed));
    let frequency = tsc_freq();
    let seconds = elapsed / frequency;
    let nanos = u128::from(elapsed % frequency) * 1_000_000_000 / u128::from(frequency);
    Duration::new(seconds, nanos as u32)
}
