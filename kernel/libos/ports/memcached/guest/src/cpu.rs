// SPDX-License-Identifier: MPL-2.0

use core::{
    cell::{Cell, RefCell},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use aster_libos::time::monotonic;
use ostd::{
    arch::cpu::context::FpuContext,
    irq::{self, DisabledLocalIrqGuard},
    task::{self, Task},
};

#[cfg(feature = "smp-check")]
use {alloc::sync::{Arc, Weak}, ostd::mm::VmSpace};

pub struct UserCpu {
    #[cfg(feature = "smp-check")]
    active_space: RefCell<Option<Weak<VmSpace>>>,
    fpu: RefCell<FpuContext>,
    fpu_active: Cell<bool>,
    interval: Cell<Option<(Duration, bool)>>,
}

static USER_MICROS: AtomicU64 = AtomicU64::new(0);
static KERNEL_MICROS: AtomicU64 = AtomicU64::new(0);

impl UserCpu {
    pub fn new() -> Self {
        Self {
            #[cfg(feature = "smp-check")]
            active_space: RefCell::new(None),
            fpu: RefCell::new(FpuContext::new()),
            fpu_active: Cell::new(false),
            interval: Cell::new(None),
        }
    }

    #[cfg(feature = "smp-check")]
    pub fn bind(space: &Arc<VmSpace>) {
        let _guard = irq::disable_local();
        let task = Task::current().unwrap();
        task.local_data().downcast_ref::<Self>().unwrap().active_space.replace(Some(Arc::downgrade(space)));
    }

    #[cfg(feature = "smp-check")]
    pub fn unbind() {
        let _guard = irq::disable_local();
        let task = Task::current().unwrap();
        task.local_data().downcast_ref::<Self>().unwrap().active_space.take();
    }

    pub fn install() {
        task::inject_pre_schedule_handler(Self::before_schedule);
        task::inject_post_schedule_handler(Self::after_schedule);
    }

    pub fn before_user_run(_guard: &DisabledLocalIrqGuard) {
        if let Some(task) = Task::current()
            && let Some(cpu) = task.local_data().downcast_ref::<Self>()
        {
            if !cpu.fpu_active.replace(true) {
                cpu.fpu.borrow().load();
            }
            cpu.transition(Some(true));
        }
    }

    pub fn after_user_run() {
        let _guard = irq::disable_local();
        if let Some(task) = Task::current()
            && let Some(cpu) = task.local_data().downcast_ref::<Self>()
        {
            cpu.transition(Some(false));
        }
    }

    pub fn process_cpu_micros() -> [u64; 2] {
        let _guard = irq::disable_local();
        if let Some(task) = Task::current()
            && let Some(cpu) = task.local_data().downcast_ref::<Self>()
        {
            cpu.transition(Some(false));
        }
        [
            USER_MICROS.load(Ordering::Relaxed),
            KERNEL_MICROS.load(Ordering::Relaxed),
        ]
    }

    pub fn inherit() -> Self {
        let child = Self::new();
        let _guard = irq::disable_local();
        if let Some(task) = Task::current()
            && let Some(parent) = task.local_data().downcast_ref::<Self>()
        {
            let mut source = parent.fpu.borrow_mut();
            if parent.fpu_active.get() {
                source.save();
            }
            child
                .fpu
                .borrow_mut()
                .as_bytes_mut()
                .copy_from_slice(source.as_bytes());
        }
        child
    }

    pub(super) fn restore_signal_fpu(&self) {
        let _guard = irq::disable_local();
        let task = Task::current().expect("signal return outside a task");
        let current = task.local_data().downcast_ref::<Self>().expect("missing user CPU");
        current.fpu.borrow_mut().as_bytes_mut().copy_from_slice(self.fpu.borrow().as_bytes());
        current.fpu_active.set(false);
    }

    fn before_schedule(_guard: &DisabledLocalIrqGuard) {
        if let Some(task) = Task::current()
            && let Some(cpu) = task.local_data().downcast_ref::<Self>()
        {
            cpu.transition(None);
            if cpu.fpu_active.replace(false) {
                cpu.fpu.borrow_mut().save();
            }
        }
    }

    fn after_schedule(_guard: &DisabledLocalIrqGuard) {
        if let Some(task) = Task::current()
            && let Some(cpu) = task.local_data().downcast_ref::<Self>()
        {
            #[cfg(feature = "smp-check")]
            if let Some(space) = cpu.active_space.borrow().as_ref().and_then(Weak::upgrade) {
                space.activate(_guard);
            }
            cpu.transition(Some(false));
        }
    }

    fn transition(&self, next: Option<bool>) {
        let now = monotonic();
        if let Some((start, user)) = self.interval.replace(next.map(|user| (now, user))) {
            let elapsed = now.saturating_sub(start).as_micros() as u64;
            let total = if user { &USER_MICROS } else { &KERNEL_MICROS };
            total.fetch_add(elapsed, Ordering::Relaxed);
        }
    }
}
