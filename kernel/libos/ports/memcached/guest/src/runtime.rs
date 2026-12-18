// SPDX-License-Identifier: MPL-2.0

use super::*;

struct Activate<'a>(&'a Arc<VmSpace>, FsBase);

impl UserModeHooks for Activate<'_> {
    fn pre_user_run(&self, guard: &DisabledLocalIrqGuard) {
        self.0.activate(guard);
        self.1.load();
        cpu::UserCpu::before_user_run(guard);
    }
}

pub(super) fn context(
    space: &VmSpace,
    args: &[&[u8]],
    (entry, phdr, phent, phnum): (usize, usize, usize, usize),
) -> Result<UserContext, ()> {
    let args_offset = args
        .iter()
        .try_fold(PAGE, |left, arg| left.checked_sub(arg.len()))
        .ok_or(())?;
    let mut words = alloc::vec![args.len()];
    let mut offset = STACK + args_offset;
    for arg in args {
        words.push(offset);
        offset += arg.len();
    }
    words.extend([
        0, 0, 3, phdr, 4, phent, 5, phnum, 6, PAGE, 9, entry, 11, 1000, 12, 1000, 13, 1000, 14,
        1000, 0, 0,
    ]);
    let mut stack: Vec<u8> = words.into_iter().flat_map(usize::to_ne_bytes).collect();
    if stack.len() > args_offset {
        return Err(());
    }
    stack.resize(args_offset, 0);
    stack.extend(args.iter().flat_map(|arg| arg.iter().copied()));
    let stack_pages = if cfg!(any(feature = "nginx", feature = "redis-runtime", feature = "sqlite-speedtest")) {
        256
    } else {
        8
    };
    if map_page(space, STACK, &stack, 0, PageFlags::RW).is_err()
        || map_zeroed(space, STACK - stack_pages * PAGE, STACK, PageFlags::RW).is_err()
    {
        return Err(());
    }
    let mut context = UserContext::default();
    context.set_instruction_pointer(entry);
    context.set_stack_pointer(STACK);
    Ok(context)
}

// A fault or exception must never be interpreted as a syscall.
pub(super) fn next(user: &mut UserMode, space: &Arc<VmSpace>, fs: FsBase) -> ReturnReason {
    let reason = user.execute(&Activate(space, fs));
    cpu::UserCpu::after_user_run();
    reason
}
