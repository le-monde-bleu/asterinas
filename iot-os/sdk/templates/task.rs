// SPDX-License-Identifier: MPL-2.0
use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use iot_api::{Denied, TaskAttribute, TaskFinalizer, TaskInitializer};

pub struct Plugin;
static LIVE: AtomicUsize = AtomicUsize::new(0);
#[derive(Clone, Copy)]
pub struct Tag(u16);
impl TaskAttribute for Plugin {
    type Value = Tag;
    fn label(value: Tag) -> u32 {
        u32::from(value.0)
    }
}
impl TaskInitializer for Plugin {
    fn init(rank: u8) -> Result<Tag, Denied> {
        if rank == u8::MAX {
            return Err(Denied);
        }
        LIVE.fetch_add(1, SeqCst);
        Ok(Tag(256 + u16::from(rank)))
    }
}
impl TaskFinalizer for Plugin {
    fn finish(value: Tag) {
        assert!(value.0 >= 256);
        assert!(LIVE.fetch_sub(1, SeqCst) > 0);
    }
}
