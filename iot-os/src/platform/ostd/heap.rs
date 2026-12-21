// SPDX-License-Identifier: MPL-2.0

//! OSTD owns raw pointer conversion and frame metadata. The upper kernel
//! chooses the slot map, partial-slab order and empty-slab retention.
//! No heap allocation, logging or application callbacks under the bank lock.
use core::{
    alloc::{AllocError, Layout},
    marker::PhantomData,
};

use iot_api::{PartialOrder, Reclaim, SlabLimit};
use ostd::{
    mm::{
        PAGE_SIZE,
        frame::linked_list::LinkedList,
        heap::{GlobalHeapAllocator, HeapSlot, Slab, SlabMeta, SlotInfo},
    },
    sync::{LocalIrqDisabled, SpinLock},
};

use crate::recipe::GlobalHeap;

#[cfg(feature = "heap-check")]
#[path = "../../../tests/heap_probe.rs"]
mod probe;
#[cfg(feature = "mixed")]
pub(crate) use probe::pages;
#[cfg(feature = "heap-check")]
pub(super) use probe::verify;

#[ostd::global_heap_allocator]
static GLOBAL: GlobalHeap = Heap(PhantomData);

#[ostd::global_heap_allocator_slot_map]
const fn slot(layout: Layout) -> Option<SlotInfo> {
    GlobalHeap::classify(layout)
}

/// One list per occupancy state. Slabs with outstanding slots stay owned
/// even while full. No auxiliary Vec or allocation on a free path.
struct Class<const S: usize> {
    partial: LinkedList<SlabMeta<S>>,
    full: LinkedList<SlabMeta<S>>,
    spare: Option<Slab<S>>,
}

impl<const S: usize> Class<S> {
    const fn new() -> Self {
        Self {
            partial: LinkedList::new(),
            full: LinkedList::new(),
            spare: None,
        }
    }

    fn put(&mut self, slab: Slab<S>, keep: bool) {
        let n = slab.meta().nr_allocated();
        if n == 0 {
            if keep && self.spare.is_none() {
                self.spare = Some(slab);
            } else {
                drop(slab);
                #[cfg(feature = "heap-check")]
                probe::release(1);
            }
        } else if n == slab.meta().capacity() {
            self.full.push_back(slab);
        } else {
            self.partial.push_back(slab);
        }
    }

    fn take(&mut self, spread: bool) -> Result<HeapSlot, AllocError> {
        let next = if spread {
            self.partial.pop_front()
        } else {
            self.partial.pop_back()
        };
        let mut slab = if let Some(page) = next.or_else(|| self.spare.take()) {
            page
        } else {
            let page = Slab::new().map_err(|_| AllocError)?;
            #[cfg(feature = "heap-check")]
            probe::acquire(1);
            page
        };
        let result = slab.meta_mut().alloc();
        self.put(slab, false);
        result
    }

    fn give(&mut self, slot: HeapSlot, keep: bool) -> Result<(), AllocError> {
        let base = slot.paddr() / PAGE_SIZE * PAGE_SIZE;
        let mut slab = self
            .partial
            .cursor_mut_at(base)
            .and_then(|mut c| c.take_current())
            .or_else(|| {
                self.full
                    .cursor_mut_at(base)
                    .and_then(|mut c| c.take_current())
            })
            .ok_or(AllocError)?;
        let result = slab.dealloc(slot);
        self.put(slab, keep);
        result
    }
}

// Define class selection and both directions of the dispatch table together.
// Slot sizes below PAGE_SIZE are unambiguously slab-backed.
macro_rules! classes {
    ($($field:ident: $size:literal),+) => {
        struct Bank {
            $($field: Class<$size>),+
        }
        static BANK: SpinLock<Bank, LocalIrqDisabled> = SpinLock::new(Bank {
            $($field: Class::new()),+
        });

        impl Bank {
            const fn map(needed: usize, limit: usize) -> Option<SlotInfo> {
                $(if needed <= $size && $size <= limit {
                    return Some(SlotInfo::SlabSlot($size));
                })+
                None
            }

            fn take(&mut self, size: usize, spread: bool) -> Result<HeapSlot, AllocError> {
                match size {
                    $($size => self.$field.take(spread),)+
                    _ => Err(AllocError),
                }
            }

            fn give(&mut self, slot: HeapSlot, keep: bool) -> Result<(), AllocError> {
                match slot.size() {
                    $($size => self.$field.give(slot, keep),)+
                    _ => Err(AllocError),
                }
            }
        }
    }
}
#[cfg(feature = "dense")]
classes!(s16:16,s32:32,s64:64,s128:128,s256:256,s512:512,s1024:1024,s2048:2048);
#[cfg(not(feature = "dense"))]
classes!(s16: 16, s64: 64, s256: 256, s1024: 1024, s2048: 2048);

pub(crate) struct Heap<M, P, R>(PhantomData<fn() -> (M, P, R)>);
impl<M: SlabLimit, P: PartialOrder, R: Reclaim> Heap<M, P, R> {
    const SPREAD: bool = P::OLDEST_FIRST;
    const fn classify(layout: Layout) -> Option<SlotInfo> {
        const {
            assert!(M::MAX < PAGE_SIZE);
        }
        let n = layout.size();
        let align = layout.align();
        if n == 0 || align > PAGE_SIZE {
            return None;
        }
        let needed = if n > align { n } else { align };
        if let Some(info) = Bank::map(needed, M::MAX) {
            return Some(info);
        }
        // Layout bounds size by isize::MAX, so rounding to pages fits usize.
        Some(SlotInfo::LargeSlot(n.div_ceil(PAGE_SIZE) * PAGE_SIZE))
    }
}

impl<M: SlabLimit, P: PartialOrder, R: Reclaim> GlobalHeapAllocator for Heap<M, P, R> {
    fn alloc(&self, layout: Layout) -> Result<HeapSlot, AllocError> {
        let result = match Self::classify(layout).ok_or(AllocError)? {
            SlotInfo::SlabSlot(n) => BANK.lock().take(n, Self::SPREAD)?,
            SlotInfo::LargeSlot(n) => {
                let page = HeapSlot::alloc_large(n)?;
                #[cfg(feature = "heap-check")]
                probe::acquire(n / PAGE_SIZE);
                page
            }
        };
        #[cfg(feature = "heap-check")]
        probe::allocated(result.size());
        Ok(result)
    }

    fn dealloc(&self, slot: HeapSlot) -> Result<(), AllocError> {
        let size = slot.size();
        if size >= PAGE_SIZE {
            slot.dealloc_large();
            #[cfg(feature = "heap-check")]
            probe::release(size / PAGE_SIZE);
        } else {
            BANK.lock().give(slot, R::KEEP_ONE)?;
        }
        #[cfg(feature = "heap-check")]
        probe::freed();
        Ok(())
    }
}
