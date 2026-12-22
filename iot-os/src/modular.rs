// SPDX-License-Identifier: MPL-2.0
//! Single-CPU OSTD adapter. No external implementation sees an Arc or lock.
use alloc::sync::Arc;

use ext_rt_api::{Event, Key, N};

use super::engine::Engine;
use crate::{
    lifecycle::Error,
    platform::{
        CpuId, EnqueueFlags, LocalRunQueue, Scheduler, SpinLock, Task, UpdateFlags,
        inject_scheduler,
    },
    recipe::{self, Metadata, OnDispatch},
};

pub(super) const LIMIT: usize = N;
type State = Engine<recipe::Records, recipe::Control, recipe::Scheduling>;
struct Queue {
    state: State,
    tasks: [Option<Arc<Task>>; N],
    exiting: bool,
    requested: bool,
    switches: usize,
}
struct Policy(SpinLock<Queue>);
static POLICY: Policy = Policy(SpinLock::new(Queue {
    state: State::EMPTY,
    tasks: [const { None }; N],
    exiting: false,
    requested: false,
    switches: 0,
}));
pub(super) fn install() {
    inject_scheduler(&POLICY)
}
fn meta(t: &Task) -> &Metadata {
    t.data().downcast_ref::<Metadata>().unwrap()
}

struct Pending(Key);
impl Drop for Pending {
    fn drop(&mut self) {
        POLICY
            .0
            .disable_irq()
            .lock()
            .state
            .abort(self.0)
            .expect("cancel unpublished task")
    }
}

pub(super) fn spawn(rank: u8, body: impl FnOnce() + Send + 'static) -> Result<(), Error> {
    let delay = recipe::DEADLINES
        .iter()
        .find(|&&(r, _)| r == rank)
        .map_or(1000, |&(_, d)| d);
    let key = POLICY
        .0
        .disable_irq()
        .lock()
        .state
        .reserve(rank, crate::now() as u64, delay)
        .map_err(|_| Error::Full)?;
    let pending = Pending(key);
    #[cfg(feature = "runtime")]
    let (body, extension) = {
        use crate::lifecycle::Controller;
        let entry = Controller(crate::runtime::Initialize).prepare(&Some(rank), body)?;
        let field = entry.guard().field();
        (move || entry.run(), field)
    };
    #[cfg(not(feature = "runtime"))]
    let extension = Default::default();
    let data = recipe::Header { key, extension };
    crate::platform::spawn(body, data).map_err(|_| Error::Build)?;
    // OSTD may already have dispatched and retired this generation.
    core::mem::forget(pending);
    Ok(())
}

impl Scheduler<Task> for Policy {
    fn enqueue(&self, t: Arc<Task>, flags: EnqueueFlags) -> Option<CpuId> {
        let mut q = self.0.disable_irq().lock();
        t.schedule_info().cpu.set_if_is_none(CpuId::bsp()).ok()?;
        let k = meta(&t).key;
        let wake = matches!(flags, EnqueueFlags::Wake);
        if wake {
            assert!(Arc::ptr_eq(&t, q.tasks[k.i()].as_ref().unwrap()))
        } else {
            assert!(q.tasks[k.i()].is_none());
            q.tasks[k.i()] = Some(t);
        }
        #[cfg(not(feature = "m7-meter"))]
        let urgent = q.state.enqueue(k, wake).expect("reserved or sleeping");
        #[cfg(feature = "m7-meter")]
        let urgent = crate::meter::time(0, || {
            q.state.enqueue(k, wake).expect("reserved or sleeping")
        });
        urgent.then_some(CpuId::bsp())
    }
    fn local_rq_with(&self, f: &mut dyn FnMut(&dyn LocalRunQueue<Task>)) {
        f(&*self.0.disable_irq().lock())
    }
    fn mut_local_rq_with(&self, f: &mut dyn FnMut(&mut dyn LocalRunQueue<Task>)) {
        f(&mut *self.0.disable_irq().lock())
    }
}
impl LocalRunQueue<Task> for Queue {
    fn current(&self) -> Option<&Arc<Task>> {
        self.tasks[self.state.current?.i()].as_ref()
    }
    fn update_current(&mut self, flags: UpdateFlags) -> bool {
        let event = match flags {
            UpdateFlags::Tick => Event::Tick,
            UpdateFlags::Wait => Event::Wait,
            UpdateFlags::Exit => Event::Exit,
            UpdateFlags::Yield => Event::Yield,
        };
        self.exiting = event == Event::Exit;
        let ask = self.state.update(event, recipe::QUANTUM);
        self.requested |= event == Event::Tick && ask;
        ask
    }
    fn try_pick_next(&mut self) -> Option<&Arc<Task>> {
        let prev = self.state.current;
        #[cfg(not(feature = "m7-meter"))]
        let k = self.state.pick()?;
        #[cfg(feature = "m7-meter")]
        let k = crate::meter::time(1, || self.state.pick())?;
        if core::mem::take(&mut self.requested) && prev.is_some() && prev != Some(k) {
            self.switches += 1
        }
        let next = self.current().unwrap();
        assert_eq!(meta(next).key, k);
        meta(next).extension.dispatched();
        Some(next)
    }
    fn dequeue_current(&mut self) -> Option<Arc<Task>> {
        let k = self.state.current?;
        self.requested = false;
        self.state.detach(k, self.exiting).unwrap();
        let t = if self.exiting {
            self.tasks[k.i()].take().unwrap()
        } else {
            self.tasks[k.i()].as_ref().unwrap().clone()
        };
        t.schedule_info().cpu.set_to_none();
        Some(t)
    }
}

#[cfg(feature = "runtime")]
pub(crate) fn propose() {} // The reviewed owner already maintains its own index.
#[cfg(feature = "runtime")]
pub(crate) fn current_value() -> crate::runtime::Value {
    let q = POLICY.0.disable_irq().lock();
    meta(q.current().unwrap()).extension.value().unwrap()
}
pub(super) fn report() {
    let (live, finished, blocks, wakes, requests, switches, picks) = {
        let q = POLICY.0.disable_irq().lock();
        let s = &q.state;
        (
            s.live(),
            s.finished,
            s.blocks,
            s.wakes,
            s.requests,
            q.switches,
            s.picks,
        )
    };
    crate::platform::early_println!(
        "M4 live={} finished={} blocks={} wakes={} requests={} switches={} picks={} bytes={}",
        live,
        finished,
        blocks,
        wakes,
        requests,
        switches,
        picks,
        size_of::<Queue>()
    );
}

#[cfg(feature = "module-probe")]
pub(super) fn probe() {
    use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    use crate::{platform, services};
    static ORDER: AtomicUsize = AtomicUsize::new(0);
    static RUN: AtomicUsize = AtomicUsize::new(0);
    static WAIT: platform::sync::WaitQueue = platform::sync::WaitQueue::new();
    let guard = platform::disable_preempt();
    for (id, rank) in [(1, 1), (2, 7), (3, 1)] {
        services::spawn(rank, move || {
            ORDER
                .try_update(SeqCst, SeqCst, |x| Some(x * 10 + id))
                .unwrap();
        })
        .unwrap();
    }
    {
        let mut q = POLICY.0.disable_irq().lock();
        let id = (0..3)
            .map(|i| q.state.at(i).unwrap())
            .max_by_key(|j| j.sequence)
            .unwrap()
            .key;
        let v = q.state.version;
        q.state.change(id, 5, v).unwrap();
        assert!(q.state.change(id, 1, v).is_err());
    }
    drop(guard);
    while ORDER.load(SeqCst) < 100 {
        services::yield_now()
    }
    platform::early_println!("M4 order={}", ORDER.load(SeqCst));
    services::spawn(1, || {
        WAIT.wait_until(|| (RUN.load(SeqCst) == 1).then_some(()));
        RUN.store(2, SeqCst);
    })
    .unwrap();
    services::yield_now();
    RUN.store(1, SeqCst);
    WAIT.wake_one();
    while RUN.load(SeqCst) != 2 {
        services::yield_now()
    }
    static START: AtomicUsize = AtomicUsize::new(0);
    let guard = platform::disable_preempt();
    services::spawn(2, || {
        START.store(1, SeqCst);
    })
    .unwrap();
    let now = crate::now();
    while crate::now().wrapping_sub(now) < 4 {
        core::hint::spin_loop()
    }
    let locked = START.load(SeqCst);
    drop(guard);
    let now = crate::now();
    while crate::now().wrapping_sub(now) < 5 {
        core::hint::spin_loop()
    }
    let busy = START.load(SeqCst);
    // Like P13, reach OSTD's run_new_task -> might_preempt without yielding.
    // Neither FIFO nor EDF requests preemption for this later rank-2 job.
    services::spawn(2, || {}).unwrap();
    let point = START.load(SeqCst);
    services::yield_now();
    assert_eq!(START.load(SeqCst), 1);
    // EDF may have resumed the root ahead of the later control task.
    services::yield_now();
    platform::early_println!(
        "M4 guarded={} busy={} before_yield={} after=1",
        locked,
        busy,
        point
    );
}
