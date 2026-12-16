// SPDX-License-Identifier: MPL-2.0
//! Two consumers, two requests each. Only the observer adopts withdrawn reads.
use alloc::sync::Arc;
use aster_libos::block::{BioSegment, ExitRead, lookup_by_name};
use ostd::task::Task;

use super::Threads;

pub(super) struct Pair {
    owner: Option<Arc<()>>,
    reads: [Option<ExitRead>; 2],
    buffers: [Option<BioSegment>; 2],
}

impl Pair {
    fn start(tid: u32) -> Option<Self> {
        let disk = lookup_by_name("vda")?;
        let owner = Arc::new(());
        let base = 8 + 2 * (tid as usize - 2);
        let (a, x) = ExitRead::submit_at(disk.as_ref(), &owner, base)?;
        let (b, y) = ExitRead::submit_at(disk.as_ref(), &owner, base + 1)?;
        while !a.published() || !b.published() {
            Task::yield_now();
        }
        let pair = Self {
            owner: Some(owner),
            reads: [Some(a), Some(b)],
            buffers: [Some(x), Some(y)],
        };
        pair.pending().then_some(pair)
    }

    pub(super) fn pending(&self) -> bool {
        self.reads.iter().all(|slot| slot.as_ref().is_some_and(ExitRead::pending))
    }

    pub(super) fn withdraw(mut self) -> Self {
        self.buffers = [None, None];
        self.owner = None;
        self
    }

    // Collect completed records independently, retaining each request identity.
    fn poll(&mut self, live: bool) -> Option<usize> {
        if self.owner.is_some() != live {
            return None;
        }
        for slot in 0..2 {
            if !self.reads[slot].as_ref().is_some_and(ExitRead::finished) {
                continue;
            }
            let read = self.reads[slot].take()?;
            let id = slot + if live { 2 } else { 0 };
            let ok = if live {
                read.receive(self.buffers[slot].take()?, 0x40 + id as u8)
            } else {
                read.drain()
            };
            if !ok {
                ostd::early_println!("MULTI bad id={}", id);
                return None;
            }
            let action = if live { "delivered" } else { "discarded" };
            ostd::early_println!("MULTI ack id={} {} released", id, action);
            return Some(id + 1);
        }
        Task::yield_now();
        Some(0)
    }
}

pub(super) fn step(
    threads: &Threads,
    tid: u32,
    op: usize,
    local: &mut Option<Pair>,
) -> Option<usize> {
    match (tid, op) {
        (2 | 3, 0) if local.is_none() => {
            *local = Some(Pair::start(tid)?);
            ostd::early_println!("MULTI published tid={} pending=2", tid);
            Some(0)
        }
        (1, 1) if local.is_none() => {
            let pair = threads.withdrawn.lock().take()?;
            if !pair.pending() {
                return None;
            }
            *local = Some(pair);
            ostd::early_println!("MULTI gate tid=2 cleared");
            Some(0)
        }
        (1 | 3, 2) => local.as_mut()?.poll(tid == 3),
        _ => None,
    }
}
