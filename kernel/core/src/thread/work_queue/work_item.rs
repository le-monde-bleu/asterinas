// SPDX-License-Identifier: MPL-2.0

#![expect(dead_code)]

use aster_work_state::PendingWork;
use intrusive_collections::{LinkedListAtomicLink, intrusive_adapter};
use ostd::cpu::{CpuId, CpuSet};

use crate::prelude::*;

/// A task to be executed by a worker thread.
pub(crate) struct WorkItem {
    work_func: Box<dyn Fn() + Send + Sync>,
    cpu_affinity: CpuSet,
    pending: PendingWork,
    link: LinkedListAtomicLink,
}

intrusive_adapter!(pub(super) WorkItemAdapter = Arc<WorkItem>: WorkItem { link: LinkedListAtomicLink });

impl WorkItem {
    pub(crate) fn new(work_func: Box<dyn Fn() + Send + Sync>) -> Arc<WorkItem> {
        let cpu_affinity = CpuSet::new_full();
        Arc::new(WorkItem {
            work_func,
            cpu_affinity,
            pending: PendingWork::idle(),
            link: LinkedListAtomicLink::new(),
        })
    }

    pub(crate) fn cpu_affinity(&self) -> &CpuSet {
        &self.cpu_affinity
    }

    pub(crate) fn cpu_affinity_mut(&mut self) -> &mut CpuSet {
        &mut self.cpu_affinity
    }

    pub(super) fn is_valid_cpu(&self, cpu_id: CpuId) -> bool {
        self.cpu_affinity.contains(cpu_id)
    }

    pub(super) fn set_processing(&self) {
        self.pending.release_reservation();
    }

    pub(super) fn try_pending(&self) -> bool {
        self.pending.try_reserve()
    }

    pub(super) fn call_work_func(&self) {
        (self.work_func)()
    }
}
