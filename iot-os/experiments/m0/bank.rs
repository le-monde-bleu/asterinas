// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]

use core::alloc::Layout;
pub const SMALL: usize = 256;
pub const PAGE: usize = 4096;

// Private, non-Clone page and slot types are supplied by the adapter.
pub trait Page: Sized {
    type Slot;
    fn new() -> Option<Self>;
    fn used(&self) -> usize;
    fn owns(&self, slot: &Self::Slot) -> bool;
    fn take(&mut self) -> Option<Self::Slot>;
    fn give(&mut self, slot: Self::Slot) -> Option<()>;
    fn size(slot: &Self::Slot) -> usize;
    fn large(bytes: usize) -> Option<Self::Slot>;
    fn release(slot: Self::Slot) -> Option<()>;
}
pub const fn size(layout: Layout) -> Option<usize> {
    let n = layout.size();
    if n == 0 || layout.align() > PAGE {
        None
    } else if n <= SMALL && layout.align() <= SMALL {
        Some(SMALL)
    } else {
        Some(n.div_ceil(PAGE) * PAGE)
    }
}

// Fixed-capacity first fit, no allocation for metadata. Free empty pages immediately.
pub struct Bank<P> {
    pages: [Option<P>; 128],
    pub counts: [usize; 4],
}
impl<P: Page> Bank<P> {
    pub const fn new() -> Self {
        Self {
            pages: [const { None }; 128],
            counts: [0; 4],
        }
    }
    pub fn alloc(&mut self, layout: Layout) -> Option<P::Slot> {
        let n = size(layout)?;
        if n != SMALL {
            let slot = P::large(n)?;
            self.counts[2] += 1;
            return Some(slot);
        }
        let index = self
            .pages
            .iter()
            .position(|p| p.as_ref().is_some_and(|v| v.used() < PAGE / SMALL))
            .or_else(|| self.pages.iter().position(Option::is_none))?;
        let page = &mut self.pages[index];
        if page.is_none() {
            *page = Some(P::new()?);
        }
        let slot = page.as_mut()?.take()?;
        self.counts[0] += 1;
        Some(slot)
    }
    pub fn free(&mut self, slot: P::Slot) -> Option<()> {
        if P::size(&slot) != SMALL {
            P::release(slot)?;
            self.counts[3] += 1;
        } else {
            let entry = self
                .pages
                .iter_mut()
                .find(|e| e.as_ref().is_some_and(|p| p.owns(&slot)))?;
            let p = entry.as_mut()?;
            p.give(slot)?;
            if p.used() == 0 {
                *entry = None;
            }
            self.counts[1] += 1;
        }
        Some(())
    }
}
