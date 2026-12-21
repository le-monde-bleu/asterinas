// SPDX-License-Identifier: MPL-2.0
static FIRST: AtomicUsize = AtomicUsize::new(0);
static LEAST: AtomicUsize = AtomicUsize::new(usize::MAX);
fn sample() {
    let bytes = osdk_frame_allocator::load_total_free_size();
    LEAST.fetch_min(bytes, SeqCst);
}
fn begin() {
    FIRST.store(osdk_frame_allocator::load_total_free_size(), SeqCst);
    sample();
}
fn end() {
    sample();
    ostd::early_println!("M0 free={} min={} end={}", FIRST.load(SeqCst),
        LEAST.load(SeqCst), osdk_frame_allocator::load_total_free_size());
}
