// SPDX-License-Identifier: MPL-2.0
//! Mapping rules. The caller owns the address-space lock, page tables and fault policy.
#![no_std]
#![forbid(unsafe_code)]

use core::ops::Range;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    NoMemory,
    Denied,
}

pub fn length(len: usize, page: usize, cap: usize) -> Result<usize, Error> {
    if len == 0 || !page.is_power_of_two() {
        return Err(Error::Invalid);
    }
    len.checked_next_multiple_of(page)
        .filter(|n| *n <= cap)
        .ok_or(Error::NoMemory)
}

/// Aligned empty mprotect succeeds even at the top of the address space.
pub fn interval(addr: usize, len: usize, page: usize, cap: usize, protect: bool)
    -> Result<Range<usize>, Error>
{
    if !page.is_power_of_two() || !addr.is_multiple_of(page) {
        return Err(Error::Invalid);
    }
    if protect && len == 0 {
        return Ok(addr..addr);
    }
    let size = length(len, page, cap)?;
    let end = addr.checked_add(size).filter(|v| *v <= cap).ok_or(Error::NoMemory)?;
    Ok(addr..end)
}

/// Return old and new exclusive page boundaries, independent of the byte break.
pub fn heap_tail(old: usize, new: usize, page: usize) -> Option<(usize, usize)> {
    if !page.is_power_of_two() {
        return None;
    }
    Some((old.checked_next_multiple_of(page)?, new.checked_next_multiple_of(page)?))
}

/// Maximum write permission persists across changes of current protection.
pub fn may_write(readable: bool, writable: bool, shared: bool, write: bool) -> Result<bool, Error> {
    let ceiling = !shared || writable;
    if !readable || (write && !ceiling) {
        return Err(Error::Denied);
    }
    Ok(ceiling)
}

pub fn valid_offset(offset: usize, length: usize) -> bool {
    offset.checked_add(length).is_some_and(|end| end < isize::MAX as usize)
}

/// Both ends supply their own page reference and error type, including deferred I/O.
/// The mapping constructor has already checked the entire backing extent.
pub fn fetch<T, E>(base: usize, relative: usize, get: impl FnOnce(usize) -> Result<T, E>,
                   overflow: impl FnOnce() -> E) -> Result<T, E> {
    get(base.checked_add(relative).ok_or_else(overflow)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds() {
        assert_eq!(interval(4096, 1, 4096, 8192, false), Ok(4096..8192));
        assert_eq!(interval(4096, 4097, 4096, 8192, true), Err(Error::NoMemory));
        assert_eq!(interval(3, 0, 4096, 8192, true), Err(Error::Invalid));
        assert_eq!(interval(0, 0, 4096, 8192, true), Ok(0..0));
        assert_eq!(interval(0, 0, 4096, 8192, false), Err(Error::Invalid));
        assert!(length(usize::MAX, 4096, usize::MAX).is_err());
        assert!(!valid_offset(isize::MAX as usize - 4096, 4096));
    }

    #[test]
    fn heap() {
        assert_eq!(heap_tail(1, 2, 4096), Some((4096, 4096)));
        assert_eq!(heap_tail(4097, 4, 4096), Some((8192, 4096)));
        assert_eq!(heap_tail(0, usize::MAX, 4096), None);
    }

    #[test]
    fn rights() {
        assert_eq!(may_write(true, false, true, false), Ok(false));
        assert_eq!(may_write(true, false, true, true), Err(Error::Denied));
        assert_eq!(may_write(true, false, false, true), Ok(true));
        assert_eq!(may_write(false, true, true, true), Err(Error::Denied));
    }

    #[test]
    fn backing() {
        assert_eq!(fetch(4096, 4096, Ok, || 1), Ok(8192));
        assert_eq!(fetch(0, 0, |_| Err::<(), _>(2), || 1), Err(2));
        assert_eq!(fetch(usize::MAX, 1, |_| panic!(), || 1), Err::<(), _>(1));
    }
}
