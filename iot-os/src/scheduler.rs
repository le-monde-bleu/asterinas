// SPDX-License-Identifier: MPL-2.0

//! Single-CPU scheduler. Spawn batches are admitted at the next dispatch point.
//! A wakeup can request preemption, but cannot force an IRQ-return switch.
use alloc::{collections::VecDeque, sync::Arc};

use ostd::{
    cpu::CpuId,
    sync::SpinLock,
    task::{
        Task,
        scheduler::{EnqueueFlags, LocalRunQueue, Scheduler, UpdateFlags, inject_scheduler},
    },
};

struct Policy(SpinLock<Queue>);

struct Queue {
    current: Option<Arc<Task>>,
    ready: VecDeque<Arc<Task>>,
}

fn rank(task: &Arc<Task>) -> u8 {
    task.data()
        .downcast_ref::<u8>()
        .copied()
        .unwrap_or_default()
}

pub(super) fn install() {
    static POLICY: Policy = Policy(SpinLock::new(Queue {
        current: None,
        ready: VecDeque::new(),
    }));
    POLICY.0.lock().ready.reserve(8);
    inject_scheduler(&POLICY);
}

impl Scheduler<Task> for Policy {
    fn enqueue(&self, task: Arc<Task>, flags: EnqueueFlags) -> Option<CpuId> {
        let mut q = self.0.disable_irq().lock();
        task.schedule_info().cpu.set_if_is_none(CpuId::bsp()).ok()?;
        let urgent = flags == EnqueueFlags::Wake
            && q.current.as_ref().is_some_and(|t| rank(&task) > rank(t));
        q.ready.push_back(task);
        urgent.then_some(CpuId::bsp())
    }

    fn local_rq_with(&self, f: &mut dyn FnMut(&dyn LocalRunQueue<Task>)) {
        f(&*self.0.disable_irq().lock());
    }

    fn mut_local_rq_with(&self, f: &mut dyn FnMut(&mut dyn LocalRunQueue<Task>)) {
        f(&mut *self.0.disable_irq().lock());
    }
}

impl LocalRunQueue<Task> for Queue {
    fn current(&self) -> Option<&Arc<Task>> {
        self.current.as_ref()
    }

    fn update_current(&mut self, flags: UpdateFlags) -> bool {
        if flags == UpdateFlags::Tick {
            return self
                .current
                .as_ref()
                .is_some_and(|cur| self.ready.iter().any(|t| rank(t) > rank(cur)));
        }
        !self.ready.is_empty()
    }

    fn try_pick_next(&mut self) -> Option<&Arc<Task>> {
        // min_by_key preserves arrival order among equal ranks. Explicit yield
        // offers the CPU to another task, even one of lower rank.
        let (index, _) = self
            .ready
            .iter()
            .enumerate()
            .min_by_key(|(_, t)| u8::MAX - rank(t))?;
        let next = self.ready.remove(index)?;
        if let Some(prev) = self.current.replace(next) {
            self.ready.push_back(prev);
        }
        self.current.as_ref()
    }

    fn dequeue_current(&mut self) -> Option<Arc<Task>> {
        self.current
            .take()
            .inspect(|t| t.schedule_info().cpu.set_to_none())
    }
}
