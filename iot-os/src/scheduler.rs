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

pub(super) const LIMIT: usize = 8;
#[cfg(feature = "slice")]
static SLICING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
#[cfg(feature = "slice")]
pub(super) fn enable_slice(_: crate::contract::Timer) {
    SLICING.store(true, core::sync::atomic::Ordering::Release);
    ostd::early_println!("IOT SLICE enabled");
}
struct Policy(SpinLock<Queue>);
#[cfg(feature = "slice")]
type Slice = crate::quantum::Quantum<{ if cfg!(feature = "quantum3") { 3 } else { 1 } }>;
#[cfg(feature = "levels")]
use crate::levels::{Cause, Ranked, Routes};
#[cfg(all(feature = "levels", not(feature = "wait-oldest")))]
type Events = Routes<Ranked, Ranked, Ranked, Ranked>;
#[cfg(feature = "wait-oldest")]
type Events = Routes<Ranked, crate::levels::Oldest, Ranked, Ranked>;
struct Queue {
    #[cfg(feature = "runtime")]
    proposed: Option<(crate::assembly::Ready<LIMIT>, crate::assembly::Ticket)>,
    #[cfg(feature = "levels")]
    cause: Cause,
    #[cfg(feature = "slice")]
    quantum: Slice,
    tasks: Tasks<Handle, LIMIT, recipe::ReadyStore<LIMIT>>,
    #[cfg(feature = "levels")]
    levels: crate::levels::Levels<crate::levels::ByParity<{ cfg!(feature = "parity") }>, LIMIT>,
    priority: bool,
    exiting: bool,
}

fn metadata(task: &Task) -> &Metadata {
    task.data()
        .downcast_ref::<Metadata>()
        .expect("assembled task")
}
fn rank(task: &Task) -> u8 {
    let data = metadata(task);
    debug_assert!(usize::from(data.slot) < LIMIT);
    #[cfg(feature = "levels")]
    {
        data.dynamic.load(core::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(feature = "levels"))]
    {
        data.attributes.0
    }
}

#[cfg(feature = "counted")]
pub(super) fn dispatches() -> usize {
    let queue = POLICY.0.disable_irq().lock();
    metadata(queue.current().unwrap())
        .extension
        .load(core::sync::atomic::Ordering::Relaxed)
}
static POLICY: Policy = Policy(SpinLock::new(Queue {
    #[cfg(feature = "runtime")]
    proposed: None,
    #[cfg(feature = "slice")]
    quantum: Slice::new(),
    #[cfg(feature = "levels")]
    cause: Cause::Yield,
    tasks: Tasks::new(),
    #[cfg(feature = "levels")]
    levels: crate::levels::Levels::new(),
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
    #[cfg(feature = "levels")]
    fn refresh(&mut self) {
        let view = self.tasks.ready();
        let mut ranks = [0; LIMIT];
        let n = if self.priority { view.items().len() } else { 0 };
        for (dst, &id) in ranks[..n].iter_mut().zip(view.items()) {
            *dst = rank(&self.tasks.candidate(id).unwrap().0);
        }
        self.levels.rebuild(&ranks[..n]);
    }
    fn request(&self, event: Event, task: &Task) -> bool {
        let Some(cur) = self.current() else {
            return false;
        };
        #[cfg(feature = "slice")]
        if SLICING.load(core::sync::atomic::Ordering::Acquire) {
            return recipe::Sliced::request(event, &rank(cur), &rank(task));
        }
        #[cfg(feature = "runtime")]
        if crate::runtime::active() {
            return crate::runtime::request(event, rank(cur), rank(task));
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
        #[cfg(feature = "levels")]
        self.refresh();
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
        #[cfg(feature = "levels")]
        q.refresh();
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
        #[cfg(feature = "levels")]
        {
            self.cause = match flags {
                UpdateFlags::Wait => Cause::Wait,
                UpdateFlags::Exit => Cause::Exit,
                UpdateFlags::Tick => Cause::Tick,
                UpdateFlags::Yield => Cause::Yield,
            };
        }
        self.exiting = flags == UpdateFlags::Exit;
        let ready = self.tasks.ready();
        if flags == UpdateFlags::Tick {
            #[cfg(feature = "runtime")]
            if crate::runtime::active() {
                return !ready.items().is_empty() && crate::runtime::tick();
            }
            let request = ready
                .items()
                .iter()
                .any(|&id| self.request(Event::Tick, &self.tasks.candidate(id).unwrap().0));
            #[cfg(feature = "slice")]
            let request = self.quantum.tick(request);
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
            #[cfg(feature = "levels")]
            {
                Events::choose(&self.cause, self.levels.pick())
            }
            #[cfg(not(feature = "levels"))]
            recipe::Priority::pick(ranks, after_exit)
        } else {
            recipe::Fifo::pick(ranks, after_exit)
        };
        #[cfg(feature = "runtime")]
        let choice = if crate::runtime::active() {
            self.proposed
                .take()
                .filter(|(snapshot, _)| snapshot == &view)
                .and_then(|(_, id)| ids.iter().position(|t| *t == id))
        } else {
            choice
        };
        let ticket = choice.and_then(|i| ids.get(i)).copied().unwrap_or(first);
        self.tasks.dispatch(ticket).expect("ready under lock");
        #[cfg(feature = "levels")]
        self.refresh();
        #[cfg(feature = "slice")]
        {
            self.quantum = Slice::new();
        }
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

// Only live ready tickets or the running task can be targeted. Commit
// and re-index under one IRQ guard. Reschedule at the next safe point.
#[cfg(feature = "levels")]
impl Queue {
    fn change(&mut self, id: Option<crate::assembly::Ticket>, value: u8) -> Result<u8, Reject> {
        let task = match id {
            Some(t) => &self.tasks.candidate(t).ok_or(Reject::Stale)?.0,
            None => self.current().ok_or(Reject::Stale)?,
        };
        let old = metadata(task)
            .dynamic
            .swap(value, core::sync::atomic::Ordering::Relaxed);
        self.refresh();
        Ok(old)
    }
}
#[cfg(feature = "levels")]
pub(super) fn change(id: Option<crate::assembly::Ticket>, value: u8) -> Result<u8, Reject> {
    POLICY.0.disable_irq().lock().change(id, value)
}
#[cfg(feature = "levels")]
pub(super) fn last_ready() -> crate::assembly::Ticket {
    *POLICY
        .0
        .disable_irq()
        .lock()
        .tasks
        .ready()
        .items()
        .last()
        .unwrap()
}

#[cfg(feature = "runtime")]
pub(crate) fn current_value() -> crate::runtime::Value {
    let queue = POLICY.0.disable_irq().lock();
    metadata(queue.current().unwrap())
        .extension
        .value()
        .expect("managed task")
}

/// Prepare at voluntary scheduling boundaries. No third-party code runs
/// under the IRQ lock. Enqueue/requeue changes the snapshot and invalidates
/// the proposal, including when the same task acquired a fresh ticket.
#[cfg(feature = "runtime")]
pub(crate) fn propose() {
    let _guard = ostd::task::disable_preempt();
    let mut ranks = [0u8; LIMIT];
    let mut positions = [0usize; LIMIT];
    let mut n = 0;
    let view = {
        let queue = POLICY.0.disable_irq().lock();
        let view = queue.tasks.ready();
        for (index, id) in view.items().iter().enumerate() {
            let task = &queue.tasks.candidate(*id).unwrap().0;
            if metadata(task).extension.value().is_some() {
                ranks[n] = rank(task);
                positions[n] = index;
                n += 1;
            }
        }
        view
    };
    if n == 0 {
        return;
    }
    let chosen = crate::runtime::choose(&ranks[..n]);
    let mut queue = POLICY.0.disable_irq().lock();
    if queue.tasks.ready() == view {
        queue.proposed = Some((view, view.items()[positions[chosen]]));
    }
}
