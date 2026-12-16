// SPDX-License-Identifier: MPL-2.0
//! Synchronous self-directed standard signals for static x86-64 musl.
//! The saved context never comes from a user-provided frame. This subset
//! does not implement Linux ucontext editing, nesting or remote delivery.
use super::{FsBase, MAX_USERSPACE_VADDR, Threads, UserContext, UserContextApi, VmIo, VmSpace, cpu::UserCpu};
use alloc::boxed::Box;

const RESTORER: u64 = 0x04000000;
const RESTART: u64 = 0x10000000;
pub(super) const UNBLOCKABLE: u64 = (1 << 8) | (1 << 18);

struct Saved {
    context: UserContext,
    mask: u64,
    fs: FsBase,
    cpu: UserCpu,
    return_sp: usize,
}

#[derive(Default)]
pub(super) struct Delivery {
    pending: u64,
    saved: Option<Box<Saved>>,
}

fn callable([handler, flags, restorer, _]: [u64; 4]) -> bool {
    let user = 2..MAX_USERSPACE_VADDR as u64;
    user.contains(&handler) && user.contains(&restorer)
        && flags & RESTORER != 0 && flags & !(RESTORER | RESTART) == 0
}

impl Delivery {
    pub(super) fn send(&mut self, threads: &Threads, current: u32, tid: u32, sig: i32) -> isize {
        if !aster_linux_ops::valid_thread_target(None, tid) || !(0..=64).contains(&sig) {
            return -22;
        }
        if tid != current {
            return if tid > threads.next_id.load(core::sync::atomic::Ordering::Relaxed).saturating_add(1) { -3 } else { -95 };
        }
        if sig == 0 { return 0; }
        if sig > 31 || UNBLOCKABLE & (1 << (sig-1)) != 0 { return -95; }
        let action = threads.signal_actions.lock()[sig as usize];
        if action[0] == 1 { return 0; }
        if !callable(action) || self.saved.is_some() { return -95; }
        self.pending |= 1 << (sig-1);
        0
    }

    pub(super) fn deliver(&mut self, threads: &Threads, space: &VmSpace, context: &mut UserContext, fs: FsBase, mask: &mut u64) -> Result<(), ()> {
        while self.saved.is_none() && self.pending & !*mask != 0 {
            let bit = (self.pending & !*mask).trailing_zeros();
            self.pending &= !(1 << bit);
            let action = threads.signal_actions.lock()[bit as usize + 1];
            if action[0] == 1 { continue; }
            if !callable(action) { return Err(()); }
            // Follow aster-core's x86-64 signal stack ABI, including red zone.
            let return_sp = context.stack_pointer().checked_sub(128).ok_or(())? & !15;
            let sp = return_sp.checked_sub(8).ok_or(())?;
            space.writer(sp, 8).and_then(|mut w| w.write_val(&action[2])).map_err(|_| ())?;
            self.saved = Some(Box::new(Saved {
                context: context.clone(), mask: *mask, fs, cpu: UserCpu::inherit(), return_sp,
            }));
            *mask = (*mask | action[3] | (1 << bit)) & !UNBLOCKABLE;
            context.set_stack_pointer(sp);
            context.set_instruction_pointer(action[0] as usize);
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
