// SPDX-License-Identifier: MPL-2.0
//! Boot probe only. No client-supplied callbacks or transferable IRQ token.
use core::sync::atomic::Ordering::SeqCst;

pub(super) fn arm_probe() -> usize {
    ostd::timer::register_callback_on_cpu(crate::services::tick);
    ostd::task::scheduler::enable_preemption_on_cpu();
    let _guard = ostd::irq::disable_local();
    let now = crate::now();
    crate::ALARM.store(now + 2, SeqCst);
    now
}
