// SPDX-License-Identifier: MPL-2.0
//! Fixed OSTD authority. A provider receives only class, index and occupancy.
use core::alloc::{AllocError, Layout};

use ext_mem_api::{Heap, Return, Target};
use ostd::{
    mm::{
        HasPaddr, PAGE_SIZE,
        heap::{GlobalHeapAllocator, HeapSlot, Slab, SlotInfo},
    },
    sync::{LocalIrqDisabled, SpinLock},
};

use crate::recipe::{HeapBackend, SLOT_CLASSES};

const _: () = {
    assert!(PAGE_SIZE == 4096);
    let mut i = 0;
    while i < SLOT_CLASSES.len() {
        let n = SLOT_CLASSES[i];
        assert!(n >= 16 && n <= PAGE_SIZE / 2 && n.is_power_of_two());
        assert!(i == 0 || SLOT_CLASSES[i - 1] < n);
        i += 1;
    }
};
struct Authority;
#[ostd::global_heap_allocator]
static GLOBAL: Authority = Authority;

#[ostd::global_heap_allocator_slot_map]
const fn slot(layout: Layout) -> Option<SlotInfo> {
    match ext_mem_api::classify(SLOT_CLASSES, layout) {
        None => None,
        Some(n) if n < PAGE_SIZE => Some(SlotInfo::SlabSlot(n)),
        Some(n) => Some(SlotInfo::LargeSlot(n)),
    }
}

// OSTD exposes a distinct owned frame type per slab size. The backend
// never sees the physical address or the frame, only an index in this array.
macro_rules! pages {
    ($($kind:ident: $n:literal),+) => {
        enum Page { $($kind(Slab<$n>)),+ }
        impl Page {
            fn new(size: usize) -> Result<Self, AllocError> {
                match size {
                    $($n => Ok(Self::$kind(Slab::new().map_err(|_| AllocError)?)),)+
                    _ => Err(AllocError),
                }
            }
            fn size(&self) -> usize {
                match self { $(Self::$kind(_) => $n),+ }
            }
            fn base(&self) -> usize {
                match self { $(Self::$kind(p) => p.paddr()),+ }
            }
            fn live(&self) -> usize {
                match self { $(Self::$kind(p) => p.meta().nr_allocated() as usize),+ }
            }
            fn take(&mut self) -> Result<HeapSlot, AllocError> {
                match self { $(Self::$kind(p) => p.meta_mut().alloc()),+ }
            }
            fn give(&mut self, slot: HeapSlot) -> Result<(), AllocError> {
                match self { $(Self::$kind(p) => p.dealloc(slot)),+ }
            }
        }
    }
}
pages!(A:16,B:32,C:64,D:128,E:256,F:512,G:1024,H:2048);

const N: usize = if SLOT_CLASSES.is_empty() {
    0
} else {
    ext_mem_api::LIMIT
};
struct Bank {
    backend: HeapBackend,
    pages: [Option<Page>; N],
    alloc: usize,
    free: usize,
    new: usize,
    returned: usize,
    small: usize,
    peak: usize,
}
static BANK: SpinLock<Bank, LocalIrqDisabled> = SpinLock::new(Bank {
    backend: HeapBackend::EMPTY,
    pages: [const { None }; N],
    alloc: 0,
    free: 0,
    new: 0,
    returned: 0,
    small: 0,
    peak: 0,
});

impl Bank {
    fn take(&mut self, layout: Layout) -> Result<HeapSlot, AllocError> {
        let size = slot(layout).ok_or(AllocError)?.size();
        let t = self.backend.plan(size).ok_or(AllocError)?;
        let (s, full) = match t {
            Target::Large if size >= PAGE_SIZE => {
                let s = HeapSlot::alloc_large(size)?;
                self.new += size / PAGE_SIZE;
                (s, false)
            }
            Target::New(i) | Target::Reuse(i) if size < PAGE_SIZE => {
                let cell = self.pages.get_mut(i).ok_or(AllocError)?;
                let fresh = matches!(t, Target::New(_));
                if fresh != cell.is_none() {
                    return Err(AllocError);
                }
                if fresh {
                    *cell = Some(Page::new(size)?)
                }
                let p = cell.as_mut().unwrap();
                if p.size() != size {
                    return Err(AllocError);
                }
                let s = match p.take() {
                    Ok(s) => s,
                    Err(e) => {
                        if fresh {
                            *cell = None
                        }
                        return Err(e);
                    }
                };
                if fresh {
                    self.new += 1
                }
                self.small += 1;
                (s, p.live() == PAGE_SIZE / size)
            }
            _ => return Err(AllocError),
        };
        assert_eq!(s.size(), size);
        assert!(s.paddr().is_multiple_of(layout.align()));
        self.backend.acquired(t, size, full);
        self.alloc += 1;
        self.peak = self.peak.max(self.new - self.returned);
        Ok(s)
    }
    fn give(&mut self, s: HeapSlot) -> Result<(), AllocError> {
        let size = s.size();
        if size >= PAGE_SIZE {
            assert_eq!(self.backend.release(None, size, 0), Return::Large);
            s.dealloc_large();
            self.returned += size / PAGE_SIZE;
        } else {
            let base = s.paddr() / PAGE_SIZE * PAGE_SIZE;
            let i = self
                .pages
                .iter()
                .position(|x| x.as_ref().is_some_and(|p| p.base() == base))
                .ok_or(AllocError)?;
            let p = self.pages[i].as_mut().unwrap();
            if p.size() != size || p.live() == 0 {
                return Err(AllocError);
            }
            p.give(s)?;
            let left = p.live();
            match self.backend.release(Some(i), size, left) {
                Return::Keep if left != 0 => (),
                Return::Drop if left == 0 => {
                    self.pages[i] = None;
                    self.returned += 1
                }
                _ => panic!("invalid page transition"),
            }
        }
        self.free += 1;
        Ok(())
    }
}

impl GlobalHeapAllocator for Authority {
    fn alloc(&self, l: Layout) -> Result<HeapSlot, AllocError> {
        #[cfg(feature = "mem-abort")]
        if FAIL.swap(false, core::sync::atomic::Ordering::SeqCst) {
            return Err(AllocError);
        }
        #[cfg(not(feature = "m7-meter"))]
        {
            BANK.lock().take(l)
        }
        #[cfg(feature = "m7-meter")]
        {
            crate::meter::time(2, || BANK.lock().take(l))
        }
    }
    fn dealloc(&self, s: HeapSlot) -> Result<(), AllocError> {
        #[cfg(not(feature = "m7-meter"))]
        {
            BANK.lock().give(s)
        }
        #[cfg(feature = "m7-meter")]
        {
            crate::meter::time(3, || BANK.lock().give(s))
        }
    }
}

#[cfg(feature = "mem-abort")]
static FAIL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
#[cfg(feature = "mem-abort")]
pub(crate) fn exhaust() {
    ostd::early_println!("M5 INJECT next allocation");
    FAIL.store(true, core::sync::atomic::Ordering::SeqCst);
    let _ = core::hint::black_box(alloc::boxed::Box::new([1u8; 73]));
    panic!("allocation unexpectedly succeeded")
}

#[cfg(feature = "mem-probe")]
pub(crate) fn verify() {
    use alloc::boxed::Box;
    let (boot, free, start, returned, small) = {
        let mut b = BANK.lock();
        b.peak = b.new - b.returned;
        (b.alloc, b.free, b.new, b.returned, b.small)
    };
    assert!(boot > 0);
    for (n, a) in [(0, 1), (1, 8192)] {
        assert!(
            Authority
                .alloc(Layout::from_size_align(n, a).unwrap())
                .is_err()
        );
    }
    for n in [
        1, 15, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 255, 256, 257, 511, 512, 513, 1023,
        1024, 1025, 2047, 2048, 2049, 4095, 4096, 4097,
    ] {
        for a in [1, 16, 128, 512, 2048, 4096] {
            let l = Layout::from_size_align(n, a).unwrap();
            let s = Authority.alloc(l).unwrap();
            assert_eq!(s.size(), slot(l).unwrap().size());
            assert!(s.paddr().is_multiple_of(a));
            Authority.dealloc(s).unwrap();
        }
    }
    let mut seed = 41u32;
    for _ in 0..64 {
        let mut boxes: [Option<Box<[u8; 193]>>; 32] =
            core::array::from_fn(|i| Some(Box::new([i as u8; 193])));
        for top in (1..=32).rev() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            boxes.swap((seed as usize) % top, top - 1);
            let b = boxes[top - 1].take().unwrap();
            assert!(b.iter().all(|v| *v == b[0]));
        }
    }
    let (a, d, p, r, s, peak) = {
        let b = BANK.lock();
        (
            b.alloc - boot,
            b.free - free,
            b.new - start,
            b.returned - returned,
            b.small - small,
            b.peak - (start - returned),
        )
    };
    assert!(a >= 2216 && a == d && p == r && p > 0);
    assert_eq!(s == 0, SLOT_CLASSES.is_empty());
    ostd::early_println!(
        "M5 HEAP classes={} boot={} alloc={} free={} pages={} returned={} small={} peak={} state={}",
        SLOT_CLASSES.len(),
        boot,
        a,
        d,
        p,
        r,
        s,
        peak,
        size_of::<Bank>()
    );
}

#[cfg(feature = "m7-meter")]
pub(crate) fn activity() -> (usize, usize) {
    let b = BANK.lock();
    (b.new - b.returned, b.peak)
}
