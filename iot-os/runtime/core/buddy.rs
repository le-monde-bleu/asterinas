// SPDX-License-Identifier: MPL-2.0
//! 256-byte binary buddy arena with sixteen 16-byte leaves. Node 1 is
//! the root. The free mask contains maximal disjoint subtrees only.
use core::alloc::Layout;

use crate::assembly::{self, Free, Reject};

pub(super) struct Pool {
    storage: assembly::Pool,
    free: u32,
}
#[derive(Debug)]
pub(super) struct Block {
    inner: assembly::Block,
    node: u32,
    requested: usize,
}

impl Pool {
    pub(super) fn new() -> Result<Self, Reject> {
        Ok(Self {
            storage: assembly::Pool::new()?,
            free: 1 << 1,
        })
    }
    pub(super) fn view(&self) -> Free {
        let view = self.storage.view();
        debug_assert_eq!(self.free == 2, view.fits(0, Layout::new::<[u8; 256]>()));
        view
    }
    pub(super) fn allocate(&mut self, request: Layout) -> Result<(Block, usize), Reject> {
        let needed = request.size().max(request.align()).max(16);
        if request.size() == 0 || needed > 256 {
            return Err(Reject::Range);
        }
        let bytes = needed.next_power_of_two();
        let width = 256 / bytes;
        let mut free = self.free;
        // Prefer the smallest available order, then the lowest address.
        let mut base = width;
        let mut node = loop {
            if base == 0 {
                return Err(Reject::Full);
            }
            let mask = (((1u32 << base) - 1) << base) & free;
            if mask != 0 {
                break mask.trailing_zeros();
            }
            base /= 2;
        };
        free &= !(1 << node);
        while base < width {
            node *= 2;
            free |= 1 << (node + 1);
            base *= 2;
        }
        let offset = (node as usize - width) * bytes;
        let layout = Layout::from_size_align(bytes, bytes).unwrap();
        let region = self.storage.view().propose(offset);
        let inner = self.storage.commit(layout, region)?;
        self.free = free;
        Ok((
            Block {
                inner,
                node,
                requested: request.size(),
            },
            offset,
        ))
    }
    pub(super) fn bytes<'a>(&'a mut self, block: &'a Block) -> Result<&'a mut [u8], Reject> {
        Ok(&mut self.storage.bytes(&block.inner)?[..block.requested])
    }
    pub(super) fn release(&mut self, block: Block) -> Result<(), Block> {
        let Block {
            inner,
            mut node,
            requested,
        } = block;
        if let Err(inner) = self.storage.release(inner) {
            return Err(Block {
                inner,
                node,
                requested,
            });
        }
        while node > 1 && self.free & (1 << (node ^ 1)) != 0 {
            self.free &= !(1 << (node ^ 1));
            node /= 2;
        }
        self.free |= 1 << node;
        Ok(())
    }
}
