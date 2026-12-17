// SPDX-License-Identifier: MPL-2.0
//! Acceptance-only deterministic errors at fallible guest preparation boundaries.
use alloc::sync::Arc;
use core::sync::atomic::{AtomicIsize, Ordering};
use ostd::mm::VmSpace;

static MAP: AtomicIsize = AtomicIsize::new(-1);
static TASK: AtomicIsize = AtomicIsize::new(0);

pub(super) fn reject_map() -> bool {
    MAP.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
        (n >= 0).then_some(n - 1)
    })
    .is_ok_and(|n| n == 0)
}
pub(super) fn reject_task(post_build: bool) -> bool {
    TASK.compare_exchange(
        if post_build { 2 } else { 1 },
        0,
        Ordering::AcqRel,
        Ordering::Acquire,
    )
    .is_ok()
}
pub(super) fn arm_map(after: usize) {
    MAP.store(after as _, Ordering::SeqCst);
}
pub(super) fn arm_task(post_build: bool) {
    TASK.store(if post_build { 2 } else { 1 }, Ordering::Release);
}
pub(super) fn boot(image: &[u8]) -> bool {
    if ostd::boot::boot_info()
        .kernel_cmdline
        .split_ascii_whitespace()
        .any(|arg| arg == "libos.real_oom=1")
        && !super::fault_check_pages::check()
    {
        return false;
    }
    for _ in 0..8 {
        for stack in [false, true] {
            for after in [0, 2] {
                let space = Arc::new(VmSpace::new());
                let observed = Arc::downgrade(&space);
                MAP.store(if stack { -1 } else { after }, Ordering::SeqCst);
                let loaded = super::image::load(&space, image);
                let failed = if stack {
                    let Ok(info) = loaded else { return false };
                    MAP.store(after, Ordering::SeqCst);
                    super::runtime::context(&space, &[b"rollback\0"], info).is_err()
                } else {
                    loaded.is_err()
                };
                MAP.store(-1, Ordering::SeqCst);
                drop(space);
                if !failed || observed.upgrade().is_some() {
                    return false;
                }
            }
        }
    }
    ostd::early_println!("ROLLBACK image=16 stack=16 spaces=released");
    true
}

static WRITEBACK: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub(super) fn arm_writeback() {
    WRITEBACK.store(true, Ordering::Release);
}

pub(super) fn reject_writeback() -> bool {
    WRITEBACK.swap(false, Ordering::AcqRel)
}
