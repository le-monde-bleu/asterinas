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

/// Local to one address-space owner. Shared file aliases require K's VMO key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocalKey {
    pub address: usize,
    pub private: bool,
}

pub fn wake_limit(value: u32) -> usize {
    value.cast_signed().max(1) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespaces_and_wake_count() {
        let key = LocalKey { address: 4, private: true };
        assert_ne!(key, LocalKey { private: false, ..key });
        assert!(aligned(key.address) && !aligned(5));
        assert_eq!([0, 2, u32::MAX].map(wake_limit), [1, 2, 1]);
    }

    #[test]
    fn only_one_remover() {
        let mut q = Vec::new();
        assert!(!register(&mut q, 0, 1, 3));
        assert!(q.is_empty());
        for i in 0..3 {
            assert!(register(&mut q, 1, 1, i));
        }
        assert_eq!(wake(&mut q, 1, |i| *i != 0), 1);
        assert_eq!(cancel(&mut q, |i| *i == 1), None);
        assert_eq!(cancel(&mut q, |i| *i == 2), Some(2));
        assert_eq!(q, [0]);
    }

    #[test]
    fn interruption() {
        assert_eq!(mask(2, 0, u64::MAX), Some(!UNBLOCKABLE));
        assert_eq!(mask(1, 3, 2), Some(1));
        assert_eq!(mask(3, 0, 0), None);
        assert_eq!(restart(Some(202), true), Some(202));
        assert_eq!(restart(Some(202), false), None);
        assert!(!restartable_wait(true));
    }
}
