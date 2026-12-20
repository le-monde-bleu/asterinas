// SPDX-License-Identifier: MPL-2.0
use core::sync::atomic::{AtomicU32, Ordering::SeqCst};
use iot_api::{Denied, TaskAttribute, TaskFinalizer, TaskInitializer};
static CREATED: AtomicU32 = AtomicU32::new(0);
static CLOSED: AtomicU32 = AtomicU32::new(0);
pub struct Plugin;
impl TaskAttribute for Plugin {
    type Value = u32;
    fn label(x: u32) -> u32 {
        x
    }
}
impl TaskInitializer for Plugin {
    fn init(rank: u8) -> Result<u32, Denied> {
        Ok(100 * (CREATED.fetch_add(1, SeqCst) + 1) + u32::from(rank))
    }
}
impl TaskFinalizer for Plugin {
    fn finish(_: u32) {
        assert!(CLOSED.fetch_add(1, SeqCst) < CREATED.load(SeqCst));
    }
}
