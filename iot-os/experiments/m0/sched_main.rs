// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use ostd::{
    cpu::CpuId,
    sync::{SpinLock, WaitQueue},
    task::{scheduler::*, Task, TaskOptions},
};

struct Queue {
    module: sched::Ready,
    handles: [Option<Arc<Task>>; 8],
    running: Option<usize>,
}
struct Driver(SpinLock<Queue>);
static DRIVER: Driver = Driver(SpinLock::new(Queue {
    module: sched::Ready::new(),
    handles: [const { None }; 8],
    running: None,
}));
impl Scheduler<Task> for Driver {
    fn enqueue(&self, task: Arc<Task>, flags: EnqueueFlags) -> Option<CpuId> {
        let mut q = self.0.disable_irq().lock();
        task.schedule_info().cpu.set_if_is_none(CpuId::bsp()).ok()?;
        let id = q.handles.iter().position(Option::is_none).unwrap();
        q.handles[id] = Some(task);
        q.module
            .enqueue(id, matches!(flags, EnqueueFlags::Wake))
            .then_some(CpuId::bsp())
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
        self.handles[self.running?].as_ref()
    }
    fn update_current(&mut self, flags: UpdateFlags) -> bool {
        self.module.update(flags == UpdateFlags::Tick)
    }
    fn try_pick_next(&mut self) -> Option<&Arc<Task>> {
        let id = self.module.pick(self.running)?;
        assert_ne!(Some(id), self.running);
        self.running = Some(id);
        Some(self.current().unwrap())
    }
    fn dequeue_current(&mut self) -> Option<Arc<Task>> {
        let task = self.handles[self.running.take()?].take().unwrap();
        task.schedule_info().cpu.set_to_none();
        Some(task)
    }
}

static WAIT: WaitQueue = WaitQueue::new();
static T: AtomicUsize = AtomicUsize::new(0);
static SEEN: AtomicUsize = AtomicUsize::new(0);
static ORDER: AtomicUsize = AtomicUsize::new(0);

#[ostd::main]
fn main() {
    ostd::early_println!("M0 ENTRY");
    assert_eq!(ostd::cpu::num_cpus(), 1);
    inject_scheduler(&DRIVER);
    TaskOptions::new(test).spawn().unwrap();
}

fn test() {
    for id in [1, 2] {
        TaskOptions::new(move || {
            ORDER.store(ORDER.load(SeqCst) * 10 + id, SeqCst);
        })
        .spawn()
        .unwrap();
    }
    Task::yield_now();
    assert_eq!(ORDER.load(SeqCst), 21);
    TaskOptions::new(|| {
        WAIT.wait_until(|| (T.load(SeqCst) >= 2).then_some(()));
        SEEN.store(T.load(SeqCst), SeqCst);
    })
    .spawn()
    .unwrap();
    Task::yield_now();
    ostd::timer::register_callback_on_cpu(|| {
        if T.fetch_add(1, SeqCst) == 1 {
            WAIT.wake_one();
        }
    });
    enable_preemption_on_cpu();
    while T.load(SeqCst) < 8 {
        core::hint::spin_loop();
    }
    let before = SEEN.load(SeqCst);
    Task::yield_now();
    let (w, r) = {
        let q = DRIVER.0.disable_irq().lock();
        (q.module.wakes, q.module.requests)
    };
    ostd::early_println!(
        "order=21 wakes={} tick_requests={} before={} resumed={}",
        w,
        r,
        before,
        SEEN.load(SeqCst)
    );
    assert!(w == 1 && r > 0 && SEEN.load(SeqCst) >= 2);
    ostd::early_println!("M0 PASS sched");
    ostd::power::poweroff(ostd::power::ExitCode::Success);
}
