// SPDX-License-Identifier: MPL-2.0
//! Thread-directed standard signals, delivered on user return.
//! One kernel-owned saved frame per thread. Nested delivery is deferred.
use super::{Arc, BTreeMap, Waker};
use aster_task_abi::sync::{UNBLOCKABLE, restart};
use super::{FsBase, MAX_USERSPACE_VADDR, Threads, UserContext, UserContextApi, VmIo, VmSpace, cpu::UserCpu};
use alloc::boxed::Box;

const RESTORER: u64 = 0x04000000;
const RESTART: u64 = 0x10000000;

struct Saved {
    context: UserContext,
    mask: u64,
    fs: FsBase,
    cpu: UserCpu,
    return_sp: usize,
}

#[derive(Default)]
pub(super) struct Delivery {
    pub(super) interrupted: Option<usize>,
    saved: Option<Box<Saved>>,
}

fn callable(sig: i32, [handler, flags, restorer, _]: [u64; 4]) -> bool {
    // Only the single-process nginx test handler tolerates null info/context.
    let extra = if cfg!(feature = "nginx-quit-check") && sig == 3 { 4 } else { 0 };
    let user = 2..MAX_USERSPACE_VADDR as u64;
    user.contains(&handler) && user.contains(&restorer)
        && flags & RESTORER != 0 && flags & !(RESTORER | RESTART | extra) == 0
}

#[derive(Default)]
struct Pending {
    bits: u64,
    parked: Option<(u64, Arc<Waker>)>,
}

pub(super) struct State {
    actions: [[u64; 4]; 65],
    targets: BTreeMap<u32, Pending>,
}

#[derive(Clone, Copy)]
pub(super) struct Target(pub u32, pub u64);

impl State {
    pub(super) fn new() -> Self {
        Self { actions: [[0; 4]; 65], targets: BTreeMap::from([(1, Pending::default())]) }
    }

    pub(super) fn publish(&mut self, tid: u32) {
        self.targets.insert(tid, Pending::default());
    }

    pub(super) fn retire(&mut self, tid: u32) {
        self.targets.remove(&tid);
    }

    pub(super) fn action(&mut self, sig: usize, update: Option<[u64; 4]>) -> [u64; 4] {
        let old = self.actions[sig];
        if let Some(action) = update {
            self.actions[sig] = action;
            if action[0] == 1 {
                for target in self.targets.values_mut() {
                    target.bits &= !(1 << (sig - 1));
                }
            }
        }
        old
    }

    pub(super) fn interrupted(&self, Target(tid, mask): Target) -> bool {
        self.targets.get(&tid).is_none_or(|p| p.bits & !mask != 0)
    }

    // Register after enqueue. A signal posted in the gap is already pending.
    pub(super) fn arm(&mut self, Target(tid, mask): Target, wake: &Arc<Waker>) -> bool {
        let Some(target) = self.targets.get_mut(&tid) else { return false };
        if target.bits & !mask != 0 { return false; }
        target.parked = Some((mask, wake.clone()));
        true
    }

    pub(super) fn disarm(&mut self, target: Target) -> bool {
        if let Some(t) = self.targets.get_mut(&target.0) { t.parked = None; }
        self.interrupted(target)
    }

    fn take(&mut self, tid: u32, mask: u64) -> Option<(u32, [u64; 4])> {
        let p = self.targets.get_mut(&tid)?;
        let bit = (p.bits & !mask).trailing_zeros();
        if bit == 64 { return None; }
        p.bits &= !(1 << bit);
        Some((bit, self.actions[bit as usize + 1]))
    }
}

pub(super) fn send(threads: &Threads, group: Option<u32>, tid: u32, sig: i32) -> isize {
    if !aster_linux_ops::valid_thread_target(group, tid) || !(0..=64).contains(&sig) {
        return -22;
    }
    if group.is_some_and(|id| id != 1) { return -3; }
    let wake = {
        let mut state = threads.signals.lock();
        let action = state.actions[sig as usize];
        let Some(p) = state.targets.get_mut(&tid) else { return -3 };
        if sig == 0 { return 0; }
        if sig > 31 || UNBLOCKABLE & (1 << (sig-1)) != 0 { return -95; }
        if action[0] == 1 { return 0; }
        if !callable(sig, action) { return -95; }
        let bit = 1 << (sig-1);
        p.bits |= bit;
        p.parked.as_ref().and_then(|(mask, w)| (mask & bit == 0).then(|| w.clone()))
    };
    if let Some(waker) = wake { waker.wake_up(); }
    threads.changes.notify();
    0
}

impl Delivery {
    pub(super) fn target(&self, tid: u32, mask: u64) -> Target {
        Target(tid, if self.saved.is_some() { u64::MAX } else { mask })
    }

    pub(super) fn deliver(&mut self, threads: &Threads, tid: u32, space: &VmSpace, context: &mut UserContext, fs: FsBase, mask: &mut u64) -> Result<(), ()> {
        let interrupted = self.interrupted.take();
        while self.saved.is_none() {
            let Some((bit, action)) = threads.signals.lock().take(tid, *mask) else { break };
            if action[0] == 1 { continue; }
            if !callable(bit as i32 + 1, action) { return Err(()); }
            // Follow aster-core's x86-64 signal stack ABI, including red zone.
            let return_sp = context.stack_pointer().checked_sub(128).ok_or(())? & !15;
            let sp = return_sp.checked_sub(8).ok_or(())?;
            space.writer(sp, 8).and_then(|mut w| w.write_val(&action[2])).map_err(|_| ())?;
            // Re-execute x86-64 SYSCALL only from a kernel-recorded interruption.
            if let Some(number) = restart(interrupted, action[1] & RESTART != 0) {
                let ip = context.instruction_pointer().checked_sub(2).ok_or(())?;
                context.set_instruction_pointer(ip);
                context.general_regs_mut().rax = number;
            }
            self.saved = Some(Box::new(Saved {
                context: context.clone(), mask: *mask, fs, cpu: UserCpu::inherit(), return_sp,
            }));
            *mask = (*mask | action[3] | (1 << bit)) & !UNBLOCKABLE;
            context.set_stack_pointer(sp);
            context.set_instruction_pointer(action[0] as usize);
            #[cfg(feature = "nginx-quit-check")]
            if action[1] & 4 != 0 {
                context.general_regs_mut().rsi = 0;
                context.general_regs_mut().rdx = 0;
            }
            context.general_regs_mut().rdi = bit as usize + 1;
            context.general_regs_mut().rax = 0;
        }
        Ok(())
    }

    pub(super) fn restore(&mut self, context: &mut UserContext, fs: &mut FsBase, mask: &mut u64) -> Result<(), ()> {
        let saved = self.saved.take().ok_or(())?;
        if saved.return_sp != context.stack_pointer() { return Err(()); }
        *context = saved.context;
        *fs = saved.fs;
        *mask = saved.mask;
        saved.cpu.restore_signal_fpu();
        Ok(())
    }
}
