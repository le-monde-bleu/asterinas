// SPDX-License-Identifier: MPL-2.0
//! Rules shared by kernel buckets and the single-address-space guest.
//! The owner holds its queue lock from the atomic load through insertion.
extern crate alloc;
use alloc::vec::Vec;

pub fn aligned(addr: usize) -> bool {
    addr.is_multiple_of(align_of::<u32>())
}

pub fn register<T>(queue: &mut Vec<T>, observed: u32, expected: u32, item: T) -> bool {
    if observed != expected {
        return false;
    }
    queue.push(item);
    true
}

/// Removal by exact registration identity. Absence means wake already won.
pub fn cancel<T>(queue: &mut Vec<T>, matches: impl FnMut(&T) -> bool) -> Option<T> {
    let index = queue.iter().position(matches)?;
    Some(queue.remove(index))
}

/// The owner may either wake inline or collect references for deferred wake.
pub fn wake<T>(queue: &mut Vec<T>, limit: usize, mut take: impl FnMut(&T) -> bool) -> usize {
    let mut count = 0;
    queue.retain(|item| {
        if count < limit && take(item) {
            count += 1;
            false
        } else {
            true
        }
    });
    count
}

pub const UNBLOCKABLE: u64 = (1 << 8) | (1 << 18);

pub fn mask(how: u32, old: u64, set: u64) -> Option<u64> {
    let value = match how {
        0 => old | set,
        1 => old & !set,
        2 => set,
        _ => return None,
    };
    Some(value & !UNBLOCKABLE)
}

/// Timed waits lack a restart block for the remaining deadline.
pub fn restart<T>(interrupted: Option<T>, sa_restart: bool) -> Option<T> {
    interrupted.filter(|_| sa_restart)
}

pub fn restartable_wait(has_timeout: bool) -> bool {
    !has_timeout
}
