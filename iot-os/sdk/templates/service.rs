// SPDX-License-Identifier: MPL-2.0
use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use iot_api::{Denied, ServiceInjector, ServiceRoutine};
static OPEN: AtomicUsize = AtomicUsize::new(0);

pub struct Plugin;
impl ServiceInjector for Plugin {
    fn enter(id: u16) {
        assert_eq!(id, 42);
        assert_eq!(OPEN.fetch_add(1, SeqCst), 0);
    }
    fn leave(id: u16) {
        assert_eq!(id, 42);
        assert_eq!(OPEN.fetch_sub(1, SeqCst), 1);
    }
}
impl ServiceRoutine for Plugin {
    fn call(input: u32) -> Result<u32, Denied> {
        assert_eq!(OPEN.load(SeqCst), 1);
        input.checked_mul(2).ok_or(Denied)
    }
}
