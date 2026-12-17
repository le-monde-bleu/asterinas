// SPDX-License-Identifier: MPL-2.0
//! Linux task creation rules, without process, scheduler or VM dependencies.
#![no_std]
#![forbid(unsafe_code)]

pub mod sync;

pub const VM: u32 = 0x100;
pub const FS: u32 = 0x200;
pub const FILES: u32 = 0x400;
pub const SIGHAND: u32 = 0x800;
pub const PIDFD: u32 = 0x1000;
pub const THREAD: u32 = 0x10000;
pub const SYSVSEM: u32 = 0x40000;
pub const SETTLS: u32 = 0x80000;
pub const PARENT_SETTID: u32 = 0x100000;
pub const CHILD_CLEARTID: u32 = 0x200000;
pub const DETACHED: u32 = 0x400000;
pub const NEWUSER: u32 = 0x10000000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conflict {
    ThreadSharing,
    ThreadNamespace,
    SignalSharing,
}

/// Only the cross-flag constraints common to thread and process creation.
/// Adapters must separately enforce their own supported sets.
pub fn validate(flags: u32) -> Result<(), Conflict> {
    if flags & THREAD != 0 {
        if flags & (VM | SIGHAND) != VM | SIGHAND {
            return Err(Conflict::ThreadSharing);
        }
        if flags & (PIDFD | NEWUSER) != 0 {
            return Err(Conflict::ThreadNamespace);
        }
    }
    if flags & SIGHAND != 0 && flags & VM == 0 {
        return Err(Conflict::SignalSharing);
    }
    Ok(())
}

/// A legacy clone stack is a top. clone3 can instead supply base and size.
/// None inherits the current stack. Callers validate user address policies.
pub fn stack_top(base: Option<usize>, size: Option<usize>) -> Option<Option<usize>> {
    match base {
        None => Some(None),
        Some(addr) => addr.checked_add(size.unwrap_or(0)).map(Some),
    }
}

pub fn initialize<C>(
    mut child: C,
    top: Option<usize>,
    set_result: impl FnOnce(&mut C, usize),
    set_stack: impl FnOnce(&mut C, usize),
) -> C {
    set_result(&mut child, 0);
    if let Some(sp) = top {
        set_stack(&mut child, sp);
    }
    child
}

pub fn tls(flags: u32, value: usize) -> Option<usize> {
    (flags & SETTLS != 0).then_some(value)
}

pub fn parent_tid<E>(
    flags: u32,
    address: Option<usize>,
    tid: u32,
    store: impl FnOnce(usize, u32) -> Result<(), E>,
) -> Result<(), E> {
    if let Some(addr) = address.filter(|_| flags & PARENT_SETTID != 0) {
        store(addr, tid)?;
    }
    Ok(())
}

pub fn clear_address(flags: u32, address: usize) -> Option<usize> {
    (flags & CHILD_CLEARTID != 0).then_some(address)
}

/// Consume the registration once. As in aster-core, a failed user store
/// still permits a best-effort wake. The wake does not certify a zero store.
pub fn retire_tid(
    address: Option<usize>,
    clear: impl FnOnce(usize, u32),
    wake_one: impl FnOnce(usize),
) {
    if let Some(addr) = address.filter(|a| *a != 0) {
        clear(addr, 0);
        wake_one(addr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    #[test]
    fn sharing_matrix() {
        for flags in 0..32 {
            let mut bits = 0;
            for (i, flag) in [THREAD, VM, SIGHAND, PIDFD, NEWUSER].iter().enumerate() {
                if flags & (1 << i) != 0 { bits |= flag; }
            }
            let ok = (flags & 1 == 0 || flags == 7) && flags & 6 != 4;
            assert_eq!(validate(bits).is_ok(), ok);
        }
    }

    #[test]
    fn child_state() {
        assert_eq!(stack_top(None, None), Some(None));
        assert_eq!(stack_top(Some(usize::MAX), Some(1)), None);
        let top = stack_top(Some(8), Some(16)).unwrap();
        let init = |sp| initialize([1, 9], sp, |c, v| c[0] = v, |c, v| c[1] = v);
        assert_eq!(init(top), [0, 24]);
        assert_eq!(init(None), [0, 9]);
        assert_eq!(tls(0, 8), None);
        assert_eq!(tls(SETTLS, 8), Some(8));
    }

    #[test]
    fn tid_order_and_failure() {
        assert_eq!(parent_tid(PARENT_SETTID, Some(0), 3, |_, _| Err(14)), Err(14));
        assert_eq!(parent_tid(0, Some(8), 3, |_, _| panic!()), Ok::<_, i32>(()));
        for addr in [None, Some(0), clear_address(0, 5)] {
            retire_tid(addr, |_, _| panic!(), |_| panic!());
        }
        let state = Cell::new(1);
        retire_tid(clear_address(CHILD_CLEARTID, 8), |a, n| {
            assert_eq!((a, n), (8, 0));
            state.set(2);
        }, |a| assert_eq!((state.replace(3), a), (2, 8)));
        assert_eq!(state.get(), 3);
    }
}
