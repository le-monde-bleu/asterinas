// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![no_main]
#![forbid(unsafe_code)]
extern crate alloc;
use core::alloc::{AllocError, Layout};
use ostd::{
    mm::{
        heap::{GlobalHeapAllocator, HeapSlot, Slab, SlotInfo},
        HasPaddr, PAGE_SIZE,
    },
    sync::{LocalIrqDisabled, SpinLock},
};

const _: () = assert!(bank::PAGE == PAGE_SIZE);
struct Page(Slab<{ bank::SMALL }>);
struct Token(HeapSlot);
impl bank::Page for Page {
    type Slot = Token;
    fn new() -> Option<Self> {
        Slab::new().ok().map(Self)
    }
    fn used(&self) -> usize {
        self.0.meta().nr_allocated() as usize
    }
    fn owns(&self, slot: &Token) -> bool {
        self.0.paddr() == slot.0.paddr() / PAGE_SIZE * PAGE_SIZE
    }
    fn take(&mut self) -> Option<Token> {
        self.0.meta_mut().alloc().ok().map(Token)
    }
    fn give(&mut self, slot: Token) -> Option<()> {
        self.0.dealloc(slot.0).ok()
    }
    fn size(slot: &Token) -> usize {
        slot.0.size()
    }
    fn large(bytes: usize) -> Option<Token> {
        if bytes == 0 || !bytes.is_multiple_of(PAGE_SIZE) {
            return None;
        }
        HeapSlot::alloc_large(bytes).ok().map(Token)
    }
    fn release(slot: Token) -> Option<()> {
        if slot.0.size() < PAGE_SIZE {
            return None;
        }
        slot.0.dealloc_large();
        Some(())
    }
}
struct Driver;
#[ostd::global_heap_allocator]
static HEAP: Driver = Driver;
static STATE: SpinLock<bank::Bank<Page>, LocalIrqDisabled> = SpinLock::new(bank::Bank::new());
#[ostd::global_heap_allocator_slot_map]
const fn classify(layout: Layout) -> Option<SlotInfo> {
    match bank::size(layout) {
        Some(bank::SMALL) => Some(SlotInfo::SlabSlot(bank::SMALL)),
        Some(n) => Some(SlotInfo::LargeSlot(n)),
        None => None,
    }
}
impl GlobalHeapAllocator for Driver {
    fn alloc(&self, layout: Layout) -> Result<HeapSlot, AllocError> {
        let slot = STATE.lock().alloc(layout).ok_or(AllocError)?.0;
        if Some(slot.size()) != bank::size(layout) {
            return Err(AllocError);
        }
        Ok(slot)
    }
    fn dealloc(&self, slot: HeapSlot) -> Result<(), AllocError> {
        STATE.lock().free(Token(slot)).ok_or(AllocError)
    }
}
#[ostd::main]
fn main() {
    ostd::early_println!("M0 ENTRY");
    let before = STATE.lock().counts;
    {
        let a = core::hint::black_box(alloc::vec![7u8; 32]);
        let b = core::hint::black_box(alloc::vec![9u8; 8193]);
        assert_eq!((a[31], b[8192]), (7, 9));
        let mid = STATE.lock().counts;
        assert_eq!(mid, [before[0] + 1, before[1], before[2] + 1, before[3]]);
    }
    let after = STATE.lock().counts;
    ostd::early_println!("bank before={:?} after={:?}", before, after);
    assert_eq!(after, before.map(|v| v + 1));
    ostd::early_println!("M0 PASS bank");
    ostd::power::poweroff(ostd::power::ExitCode::Success);
}
