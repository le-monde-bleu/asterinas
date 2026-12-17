// SPDX-License-Identifier: MPL-2.0
//! Guest policy for one process. Kernel process creation remains in aster-core.

use alloc::sync::Arc;
use core::sync::atomic::Ordering;

use aster_task_abi as abi;
use ostd::{
    arch::cpu::context::{FsBase, UserContext},
    mm::{MAX_USERSPACE_VADDR, VmSpace},
    task::TaskOptions,
    user::UserContextApi,
};

use super::{Threads, WorkerSlot, WORKER_LIMIT, cpu, execute};

const SHARED: u32 = abi::VM | abi::FS | abi::FILES | abi::SIGHAND | abi::THREAD | abi::SYSVSEM;
const REQUIRED: u32 = SHARED | abi::SETTLS | abi::PARENT_SETTID | abi::CHILD_CLEARTID;

/// Legacy x86-64 clone argument order. Copy register values before task construction.
pub(super) struct Request {
    pub flags: usize,
    pub stack: usize,
    pub parent_tid: usize,
    pub child_tid: usize,
    pub tls: usize,
}

pub(super) fn spawn(
    threads: &Arc<Threads>,
    space: &Arc<VmSpace>,
    context: UserContext,
    signal_mask: u64,
    request: Request,
) -> Result<u32, isize> {
    let flags = u32::try_from(request.flags).map_err(|_| -22isize)?;
    abi::validate(flags).map_err(|_| -22isize)?;
    // musl also passes the obsolete CLONE_DETACHED flag. It has no effect.
    if flags & !abi::DETACHED != REQUIRED
        || request.stack == 0
        || request.stack >= MAX_USERSPACE_VADDR
        || request.tls >= MAX_USERSPACE_VADDR
    {
        return Err(-22);
    }
    let top = abi::stack_top(Some(request.stack), None).ok_or(-22isize)?;
    let tls = FsBase::new(abi::tls(flags, request.tls).ok_or(-22isize)?);
    let clear = abi::clear_address(flags, request.child_tid);
    let child = abi::initialize(
        context,
        top,
        |ctx, value| ctx.general_regs_mut().rax = value,
        |ctx, sp| ctx.set_stack_pointer(sp),
    );

    // The permit counts both construction and running. It is owned by the
    // closure, so even a built task that fails publication releases it.
    threads.live_workers.try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
        (n < WORKER_LIMIT).then_some(n + 1)
    }).map_err(|_| -11isize)?;
    let slot = WorkerSlot(threads.clone());
    // Never wrap into zero, the leader, or a negative Linux TID.
    let tid = threads.next_id.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
        (n < i32::MAX as u32 - 1).then_some(n + 1)
    }).map_err(|_| -11isize)? + 2;
    let child_space = space.clone();
    let child_threads = threads.clone();
    let task = TaskOptions::new(move || {
        let _slot = slot;
        let _ = execute(child_space, child_threads, child, tls, tid, clear, signal_mask);
    }).local_data(cpu::UserCpu::inherit());
    #[cfg(feature = "smp-check")]
    let task = super::smp_check::place(task, tid);
    #[cfg(feature = "rollback-check")]
    if super::fault_check::reject_task(false) {
        return Err(-11);
    }
    let task = task.build().map_err(|_| -11isize)?;
    #[cfg(feature = "rollback-check")]
    if super::fault_check::reject_task(true) {
        return Err(-11);
    }
    if threads.group_exit.load(Ordering::Acquire) != 0 {
        return Err(-4);
    }
    // No runnable child on EFAULT. A concurrent group exit is also checked
    // by execute before its first user entry.
    abi::parent_tid(flags, Some(request.parent_tid), tid, |addr, value| {
        space.writer(addr, size_of::<u32>())
            .and_then(|mut writer| writer.write_val(&value))
            .map_err(|_| -14isize)
    })?;
    threads.signals.lock().publish(tid);
    Arc::new(task).start();
    Ok(tid)
}
