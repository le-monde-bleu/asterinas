// SPDX-License-Identifier: MPL-2.0

//! Single CPU. Only bounded, built-in selection runs under the IRQ lock.
use alloc::sync::Arc;

use iot_components::{Event, Policy as SchedulePolicy};
use ostd::{
    cpu::CpuId,
    sync::SpinLock,
    task::{
        Task,
        scheduler::{EnqueueFlags, LocalRunQueue, Scheduler, UpdateFlags, inject_scheduler},
    },
};

use crate::{
    assembly::{Reject, Tasks},
    recipe::{self, Metadata, OnDispatch},
};

struct Handle(Arc<Task>);
impl PartialEq for Handle {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Handle {}

const LIMIT: usize = 8;
#[cfg(feature = "slice")]
static SLICING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
#[cfg(feature = "slice")]
pub(super) fn enable_slice(_: crate::contract::Timer) {
    SLICING.store(true, core::sync::atomic::Ordering::Release);
    ostd::early_println!("IOT SLICE enabled");
}
struct Policy(SpinLock<Queue>);
struct Queue {
    tasks: Tasks<Handle, LIMIT, recipe::ReadyStore<LIMIT>>,
    priority: bool,
    exiting: bool,
}

fn metadata(task: &Task) -> &Metadata {
    task.data()
        .downcast_ref::<Metadata>()
        .expect("assembled task")
}
fn rank(task: &Task) -> u8 {
    metadata(task).attributes.0
}

#[cfg(feature = "counted")]
pub(super) fn dispatches() -> usize {
    let queue = POLICY.0.disable_irq().lock();
    metadata(queue.current().unwrap())
        .extension
        .load(core::sync::atomic::Ordering::Relaxed)
}
static POLICY: Policy = Policy(SpinLock::new(Queue {
    tasks: Tasks::new(),
    priority: cfg!(feature = "priority"),
    exiting: false,
}));

pub(super) fn install() {
    inject_scheduler(&POLICY);
}

pub(super) fn switch(priority: bool) {
    POLICY
        .0
        .disable_irq()
        .lock()
        .replace(priority, LIMIT)
        .expect("closed workload fits");
}
#[cfg(feature = "slice")]
static REQUESTS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
#[cfg(feature = "slice")]
pub(super) fn slice_requests() -> usize {
    REQUESTS.load(core::sync::atomic::Ordering::Relaxed)
}

// Exercise the migration path with three real waiters and the root running.
pub(super) fn migration_probe() {
    let mut q = POLICY.0.disable_irq().lock();
    let old = q.priority;
    let before = q.tasks.ready();
    let current = q.current().unwrap().clone();
    assert_eq!(before.items().len(), 3);
    assert_eq!(q.replace(!old, 2), Err(Reject::Full));
    assert_eq!(q.priority, old);
    assert_eq!(before, q.tasks.ready());
    q.replace(!old, LIMIT).unwrap();
    assert_eq!(q.priority, !old);
    q.replace(old, LIMIT).unwrap();
    assert_eq!(before, q.tasks.ready());
    assert!(Arc::ptr_eq(&current, q.current().unwrap()));
}

impl Queue {
    fn request(&self, event: Event, task: &Task) -> bool {
        let Some(cur) = self.current() else {
            return false;
        };
        #[cfg(feature = "slice")]
        if SLICING.load(core::sync::atomic::Ordering::Acquire) {
            return recipe::Sliced::request(event, &rank(cur), &rank(task));
        }
        if self.priority {
            recipe::Priority::request(event, &rank(cur), &rank(task))
        } else {
            recipe::Fifo::request(event, &rank(cur), &rank(task))
        }
    }
    fn replace(&mut self, priority: bool, capacity: usize) -> Result<(), Reject> {
        let pending = self.tasks.ready();
        self.tasks.migrate(pending.items(), capacity)?;
        self.priority = priority;
        Ok(())
    }
}

impl Scheduler<Task> for Policy {
    fn enqueue(&self, task: Arc<Task>, flags: EnqueueFlags) -> Option<CpuId> {
        let mut q = self.0.disable_irq().lock();
        task.schedule_info().cpu.set_if_is_none(CpuId::bsp()).ok()?;
        let urgent = q.request(
            match flags {
                EnqueueFlags::Spawn => Event::Spawn,
                EnqueueFlags::Wake => Event::Wake,
            },
            &task,
        );
        let handle = Handle(task);
        // OSTD's enqueue result is a preemption request, not an admission
        // result. This closed workload has at most four live tasks.
        match flags {
            EnqueueFlags::Spawn => q.tasks.spawn(handle).expect("task budget"),
            EnqueueFlags::Wake => q.tasks.wake(&handle).expect("blocked task"),
        };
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
        self.tasks.current().map(|h| &h.0)
    }
    fn update_current(&mut self, flags: UpdateFlags) -> bool {
        self.exiting = flags == UpdateFlags::Exit;
        let ready = self.tasks.ready();
        if flags == UpdateFlags::Tick {
            let request = ready
                .items()
                .iter()
                .any(|&id| self.request(Event::Tick, &self.tasks.candidate(id).unwrap().0));
            #[cfg(feature = "slice")]
            if request && SLICING.load(core::sync::atomic::Ordering::Acquire) {
                REQUESTS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            }
            return request;
        }
        !ready.items().is_empty()
    }
    fn try_pick_next(&mut self) -> Option<&Arc<Task>> {
        let view = self.tasks.ready();
        let ids = view.items();
        let after_exit = core::mem::take(&mut self.exiting);
        let first = *ids.first()?;
        let mut priorities = [0; LIMIT];
        for (&id, rank_out) in ids.iter().zip(&mut priorities) {
            *rank_out = rank(&self.tasks.candidate(id)?.0);
        }
        // A policy sees only ranks. Invalid indices fall back to the oldest
        // ready task, with the final state check still performed by dispatch.
        let ranks = &priorities[..ids.len()];
        let choice = if self.priority {
            recipe::Priority::pick(ranks, after_exit)
        } else {
            recipe::Fifo::pick(ranks, after_exit)
        };
        let ticket = choice.and_then(|i| ids.get(i)).copied().unwrap_or(first);
        self.tasks.dispatch(ticket).expect("ready under lock");
        let current = self.current()?;
        metadata(current).extension.dispatched();
        Some(current)
    }
    fn dequeue_current(&mut self) -> Option<Arc<Task>> {
        let task = if self.exiting {
            self.tasks.exit()?.0
        } else {
            let t = self.current()?.clone();
            self.tasks.block().unwrap();
            t
        };
        task.schedule_info().cpu.set_to_none();
        Some(task)
    }
}
