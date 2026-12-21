// SPDX-License-Identifier: MPL-2.0
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};
static PAGES: AtomicUsize = AtomicUsize::new(0);
static HIGH: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

pub(super) fn acquire(n: usize) {
    HIGH.fetch_max(PAGES.fetch_add(n, Relaxed) + n, Relaxed);
}
pub(super) fn release(n: usize) {
    PAGES.fetch_sub(n, Relaxed);
}
pub(super) fn allocated(n: usize) {
    PEAK.fetch_max(LIVE.fetch_add(n, Relaxed) + n, Relaxed);
}
pub(super) fn freed(n: usize) {
    LIVE.fetch_sub(n, Relaxed);
}
pub(crate) fn report() {
    ostd::early_println!(
        "M0 pages={} peak_pages={} slots={} peak_slots={}",
        PAGES.load(Relaxed), HIGH.load(Relaxed), LIVE.load(Relaxed), PEAK.load(Relaxed)
    );
}
