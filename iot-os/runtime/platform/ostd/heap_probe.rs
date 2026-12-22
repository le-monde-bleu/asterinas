// SPDX-License-Identifier: MPL-2.0
//! Opt-in instrumentation. Only count completed operations. Never allocate
//! or log in callbacks. Run the trace before spawning other IoT tasks.
use alloc::{boxed::Box, sync::Arc, vec::Vec};
use core::{
    alloc::Layout,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

use ostd::mm::{PAGE_SIZE, heap::SlotInfo};

use super::slot;

static ALLOC: AtomicUsize = AtomicUsize::new(0);
static FREE: AtomicUsize = AtomicUsize::new(0);
static SMALL: AtomicUsize = AtomicUsize::new(0);
static PAGES: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static NEW: AtomicUsize = AtomicUsize::new(0);

pub(super) fn acquire(n: usize) {
    NEW.fetch_add(n, Relaxed);
    PEAK.fetch_max(PAGES.fetch_add(n, Relaxed) + n, Relaxed);
}
pub(super) fn release(n: usize) {
    PAGES.fetch_sub(n, Relaxed);
}
pub(super) fn allocated(size: usize) {
    ALLOC.fetch_add(1, Relaxed);
    if size < PAGE_SIZE {
        SMALL.fetch_add(1, Relaxed);
    }
}
pub(super) fn freed() {
    FREE.fetch_add(1, Relaxed);
}

#[repr(align(256))]
struct Aligned(u8);

// Two full slabs with one free slot each. Returning each test slot to
// its owner also checks that the full/partial lists remain consistent.
fn check_order() {
    let mut class = super::Class::<2048>::new();
    let [a, b, c, d] = core::array::from_fn(|_| class.take(false).unwrap());
    let spread = cfg!(feature = "heap-spread");
    let expected = if spread { a.paddr() } else { c.paddr() };
    class.give(a, false).unwrap();
    class.give(c, false).unwrap();
    let chosen = class.take(super::GlobalHeap::SPREAD).unwrap();
    assert_eq!(chosen.paddr(), expected);
    for item in [b, d, chosen] {
        class.give(item, false).unwrap();
    }
    assert!(class.partial.is_empty() && class.full.is_empty() && class.spare.is_none());
}

pub(crate) fn verify() {
    let max = if cfg!(feature = "heap-pages") {
        0
    } else if cfg!(feature = "heap-small") {
        256
    } else {
        2048
    };
    for n in [
        1, 16, 17, 64, 65, 256, 257, 1024, 1025, 2048, 2049, 4096, 4097,
    ] {
        for align in [1, 16, 64, 256, 1024, 2048, 4096] {
            let info = slot(Layout::from_size_align(n, align).unwrap()).unwrap();
            assert!(info.size() >= n && info.size().is_multiple_of(align));
            assert_eq!(matches!(info, SlotInfo::SlabSlot(_)), n.max(align) <= max);
        }
    }
    assert!(slot(Layout::from_size_align(1, PAGE_SIZE * 2).unwrap()).is_none());
    if max > 0 {
        check_order();
    }
    let boot = ALLOC.load(Relaxed);
    let free = FREE.load(Relaxed);
    let small = SMALL.load(Relaxed);
    let pages = PAGES.load(Relaxed);
    PEAK.store(pages, Relaxed);
    let start = NEW.load(Relaxed);
    let mut rounds = [0; 2];
    for delta in &mut rounds {
        let before = NEW.load(Relaxed);
        let aligned = Box::new(Aligned(73));
        assert_eq!(core::ptr::from_ref(&*aligned).addr() % 256, 0);
        let shared = Arc::new(7usize);
        let other = shared.clone();
        drop(shared);
        let mut v = Vec::with_capacity(17);
        v.resize(17, 42u8);
        v.resize(787, 56);
        v.resize(PAGE_SIZE + 1, 84);
        assert_eq!(v[786], 56);
        assert_eq!((v[0], v[PAGE_SIZE], *other, aligned.0), (42, 84, 7, 73));
        // Fill several slabs, punch holes and refill before the final release.
        let mut batch: [Option<Box<[u8; 193]>>; 48] =
            core::array::from_fn(|i| Some(Box::new([i as u8; 193])));
        for i in (0..48).step_by(2) {
            batch[i] = None;
        }
        for i in (0..48).step_by(2) {
            batch[i] = Some(Box::new([i as u8; 193]));
        }
        for (i, item) in batch.iter().enumerate() {
            assert_eq!(item.as_deref().unwrap(), &[i as u8; 193]);
        }
        drop((batch, aligned, v, other));
        *delta = NEW.load(Relaxed) - before;
    }
    let a = ALLOC.load(Relaxed) - boot;
    let d = FREE.load(Relaxed) - free;
    let slabs = SMALL.load(Relaxed) - small;
    let end = PAGES.load(Relaxed);
    assert!(boot > 0 && a >= 150 && d == a);
    assert_eq!(slabs == 0, max == 0);
    if !cfg!(feature = "heap-cache") {
        assert_eq!(end, pages);
    } else {
        assert!(rounds[1] < rounds[0] && end <= pages + 5);
    }
    ostd::early_println!(
        "IOT HEAP max={} spread={} cache={} boot={} alloc={} free={} slab={} start={} peak={} end={} acquired={} rounds={},{}",
        max,
        cfg!(feature = "heap-spread"),
        cfg!(feature = "heap-cache"),
        boot,
        a,
        d,
        slabs,
        pages,
        PEAK.load(Relaxed),
        end,
        NEW.load(Relaxed) - start,
        rounds[0],
        rounds[1]
    );
}

#[cfg(feature = "mixed")]
pub(crate) fn pages(reset: bool) -> (usize, usize) {
    let current = PAGES.load(Relaxed);
    if reset {
        PEAK.store(current, Relaxed);
    }
    (current, PEAK.load(Relaxed))
}
