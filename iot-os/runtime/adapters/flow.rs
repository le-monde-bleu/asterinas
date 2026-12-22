// SPDX-License-Identifier: MPL-2.0
//! Task-context adapter. No component callback runs with an IRQ or mailbox lock held.
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use ext_flow_api::*;

pub(crate) use crate::dispatch::gate::{Caller, Context, Gate, Inbox};
use crate::recipe::{Bundle, Router};
static CALLS: AtomicUsize = AtomicUsize::new(0);
static TRACE: AtomicUsize = AtomicUsize::new(0);
static COUNTER: AtomicUsize = AtomicUsize::new(0);
static FAIL: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn call(
    c: Caller,
    ctx: Context,
    allowed: bool,
    id: u8,
    input: Request,
) -> Result<Request> {
    let start = crate::platform::read_tsc();
    let mut g = Gate::<Router, Bundle>::new()?;
    #[cfg(not(feature = "m7-meter"))]
    let result = g.invoke(c, ctx, allowed, id, input);
    #[cfg(feature = "m7-meter")]
    let result = crate::meter::time(4, || g.invoke(c, ctx, allowed, id, input));
    COUNTER.fetch_add(
        crate::platform::read_tsc().wrapping_sub(start) as usize,
        Relaxed,
    );
    TRACE.store(g.trace as usize, Relaxed);
    if result.is_ok() {
        CALLS.fetch_add(1, Relaxed);
    } else {
        FAIL.fetch_add(1, Relaxed);
    }
    result
}
pub(crate) fn report() {
    crate::platform::early_println!(
        "M6 dispatch={} failed={} trace={} router_bytes={} dispatch_counter={}",
        CALLS.load(Relaxed),
        FAIL.load(Relaxed),
        TRACE.load(Relaxed),
        size_of::<Gate<Router, Bundle>>(),
        COUNTER.load(Relaxed)
    );
}

pub(crate) fn start<E: Executor>() -> E {
    let mut e = E::default();
    e.register(reject).unwrap();
    assert_eq!(e.register(reject), Err(Error::Duplicate));
    e.replace(deliver).unwrap();
    e
}
pub(crate) use crate::platform::channel::Channel;
