// SPDX-License-Identifier: MPL-2.0

//! Open-description state extracted from FileCommon and InodeHandle.
//! Adapters provide serialization, authorization, storage and user access.

#![no_std]
#![forbid(unsafe_code)]

/// Valid access modes. O_PATH and credential checks belong to the adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Access {
    Read = 0,
    Write = 1,
    ReadWrite = 2,
}

impl Access {
    pub const fn from_flags(flags: usize) -> Option<Self> {
        match flags & 3 {
            0 => Some(Self::Read),
            1 => Some(Self::Write),
            2 => Some(Self::ReadWrite),
            _ => None,
        }
    }

    pub const fn readable(self) -> bool {
        matches!(self, Self::Read | Self::ReadWrite)
    }

    pub const fn writable(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }
}

/// Shared by dup aliases. Descriptor flags such as CLOEXEC must stay outside.
pub struct OpenState<F> {
    pub access: Access,
    pub flags: F,
}

/// Serialized by the caller for the duration of a sequential transfer.
/// Positional operations never borrow this cursor.
#[derive(Debug, Default)]
pub struct Position(usize);

impl Position {
    pub const fn get(&self) -> usize {
        self.0
    }

    pub fn set<E>(&mut self, position: usize, invalid: impl FnOnce() -> E) -> Result<usize, E> {
        if position > isize::MAX as usize {
            return Err(invalid());
        }
        self.0 = position;
        Ok(position)
    }

    /// Commit only the byte count confirmed by the backend. A failed or
    /// zero-byte append must not commit the provisional end-of-file position.
    pub fn transfer<E>(
        &mut self,
        requested: usize,
        append_end: Option<usize>,
        invalid: impl Fn() -> E,
        operation: impl FnOnce(usize) -> Result<usize, E>,
    ) -> Result<usize, E> {
        let start = append_end.unwrap_or(self.0);
        if start > isize::MAX as usize {
            return Err(invalid());
        }
        let n = operation(start)?;
        if n > requested {
            return Err(invalid());
        }
        if n != 0 {
            self.set(start.checked_add(n).ok_or_else(&invalid)?, invalid)?;
        }
        Ok(n)
    }
}

/// OSTD fallible copies report an error together with a confirmed prefix.
/// Preserve a nonempty prefix, but never turn a zero-progress fault into EOF.
pub fn copied<E>(result: Result<usize, (E, usize)>) -> Result<usize, E> {
    match result {
        Err((err, 0)) => Err(err),
        Ok(n) | Err((_, n)) => Ok(n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_bits_and_independent_positions() {
        assert!(Access::from_flags(0x800).unwrap().readable());
        assert!(!Access::Read.writable() && !Access::Write.readable());
        assert!(Access::ReadWrite.readable() && Access::ReadWrite.writable());
        assert_eq!(Access::from_flags(3), None);
        let mut first = Position::default();
        let other = Position::default();
        assert_eq!(first.transfer(8, None, || 1, |_| Ok(2)), Ok(2));
        assert_eq!((first.get(), other.get()), (2, 0));
    }

    #[test]
    fn failed_and_empty_append_do_not_move() {
        let mut p = Position::default();
        assert_eq!(p.transfer(1, Some(9), || 1, |_| Err(2)), Err(2));
        assert_eq!(p.transfer(0, Some(9), || 1, |_| Ok(0)), Ok(0));
        assert_eq!(p.get(), 0);
        assert_eq!(p.transfer(2, Some(9), || 1, |_| Ok(1)), Ok(1));
        assert_eq!(p.get(), 10);
    }

    #[test]
    fn fault_and_invalid_progress() {
        let mut p = Position::default();
        assert_eq!(p.transfer(4, None, || 1, |_| copied(Err((2, 2)))), Ok(2));
        assert_eq!(p.transfer(4, None, || 1, |_| copied(Err((2, 0)))), Err(2));
        assert_eq!(p.transfer(4, None, || 1, |_| Ok(5)), Err(1));
        assert_eq!(
            p.transfer(1, Some(isize::MAX as usize), || 1, |_| Ok(1)),
            Err(1)
        );
        assert_eq!(p.get(), 2);
    }
}
