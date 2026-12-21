// SPDX-License-Identifier: MPL-2.0
//! Backend drafts carry no storage authority. Only this owner can publish a grant.
use crate::assembly::{self, Free, Reject};
use core::alloc::Layout;
use ext_mem_api::{Pool as Algorithm, Span};

#[derive(Debug)]
pub(crate) struct Block {
    grant: assembly::Block,
    span: Span,
    len: usize,
}
pub(crate) struct Arena<A> {
    storage: assembly::Pool,
    index: A,
}
impl<A: Algorithm> Arena<A> {
    pub(crate) fn new() -> Result<Self, Reject> {
        if A::EMPTY.occupied() != 0 {
            return Err(Reject::Membership);
        }
        Ok(Self {
            storage: assembly::Pool::new()?,
            index: A::EMPTY,
        })
    }
    pub(crate) fn view(&self) -> Free {
        self.storage.view()
    }
    pub(crate) fn allocate(&mut self, l: Layout) -> Result<(Block, usize), Reject> {
        if l.size() == 0 || l.size() > 256 || l.align() > 256 {
            return Err(Reject::Range);
        }
        let mut draft = self.index;
        let s = draft.take(l).ok_or(Reject::Full)?;
        if s.len < l.size() || s.len > 256 || s.len % 16 != 0 {
            return Err(Reject::Range);
        }
        let layout = Layout::from_size_align(s.len, l.align()).map_err(|_| Reject::Range)?;
        let view = self.view();
        let expected = view.after_take(s.offset, layout)?;
        if draft.occupied() != expected {
            return Err(Reject::Membership);
        }
        let grant = self.storage.commit(layout, view.propose(s.offset))?;
        self.index = draft;
        Ok((
            Block {
                grant,
                span: s,
                len: l.size(),
            },
            s.offset,
        ))
    }
    pub(crate) fn bytes<'a>(&'a mut self, b: &'a Block) -> Result<&'a mut [u8], Reject> {
        Ok(&mut self.storage.bytes(&b.grant)?[..b.len])
    }
    pub(crate) fn release(&mut self, b: Block) -> Result<(), Block> {
        if self.storage.bytes(&b.grant).is_err() {
            return Err(b);
        }
        let mut draft = self.index;
        if !draft.give(b.span) || draft.occupied() != self.view().after_release(&b.grant) {
            return Err(b);
        }
        self.storage
            .release(b.grant)
            .map_err(|grant| Block { grant, ..b })?;
        self.index = draft;
        Ok(())
    }
}
