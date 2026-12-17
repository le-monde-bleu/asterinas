// SPDX-License-Identifier: MPL-2.0

//! Pure Linux path, metadata and POSIX record-lock rules.
//! Adapters supply the namespace, authority, table identity and wait queues.

pub const EMPTY_PATH: u32 = 0x1000;
pub const NOFOLLOW: u32 = 0x100;
pub const NO_AUTOMOUNT: u32 = 0x800;
pub const REMOVE_DIR: u32 = 0x200;

pub fn valid_stat_flags(flags: u32) -> bool {
    flags & !(EMPTY_PATH | NOFOLLOW | NO_AUTOMOUNT) == 0
}

pub fn empty_allowed(flags: u32) -> bool {
    flags & EMPTY_PATH != 0
}

/// Validate combinations after adapter-specific flag and access decoding.
pub fn valid_open(
    create: bool,
    directory: bool,
    tmpfile: bool,
    path_only: bool,
    writable: bool,
) -> bool {
    if tmpfile && !path_only {
        directory && writable && !create
    } else {
        !(create && directory)
    }
}

#[derive(Default)]
pub struct Stat64 {
    pub dev: u64,
    pub ino: u64,
    pub links: u64,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub rdev: u64,
    pub size: u64,
    pub block_size: u64,
    pub blocks: u64,
    pub times: [[u64; 2]; 3],
}

impl Stat64 {
    /// x86_64 Linux struct stat, including initialized padding and spare words.
    pub fn x86_64(self) -> [u64; 18] {
        let [[a, b], [c, d], [e, f]] = self.times;
        [
            self.dev,
            self.ino,
            self.links,
            u64::from(self.mode) | (u64::from(self.uid) << 32),
            u64::from(self.gid),
            self.rdev,
            self.size,
            self.block_size,
            self.blocks,
            a,
            b,
            c,
            d,
            e,
            f,
            0,
            0,
            0,
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LockCommand {
    Query,
    Try,
    Wait,
}

pub fn lock_command(cmd: i32) -> Option<LockCommand> {
    match cmd {
        5 => Some(LockCommand::Query),
        6 => Some(LockCommand::Try),
        7 => Some(LockCommand::Wait),
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RangeError {
    Invalid,
    Overflow,
}

/// Half-open range with the kernel's OFFSET_MAX sentinel for zero length.
pub fn lock_range(base: i64, relative: i64, len: i64) -> Result<(usize, usize), RangeError> {
    let start = base.checked_add(relative).ok_or(RangeError::Overflow)?;
    if start < 0 {
        return Err(RangeError::Invalid);
    }
    let (lo, hi) = match len.cmp(&0) {
        core::cmp::Ordering::Greater => {
            (start, start.checked_add(len).ok_or(RangeError::Overflow)?)
        }
        core::cmp::Ordering::Equal => (start, i64::MAX),
        core::cmp::Ordering::Less => (start + len, start),
    };
    if lo < 0 || lo >= hi {
        return Err(RangeError::Invalid);
    }
    Ok((lo as usize, hi as usize))
}

/// POSIX record locks use the table identity, not a descriptor number or OFD.
pub fn conflicts<T: Eq>(owner: T, other: T, overlap: bool, either_writes: bool) -> bool {
    owner != other && overlap && either_writes
}

/// F_RDLCK needs read access, F_WRLCK write access. F_UNLCK needs neither.
pub fn can_set_lock(kind: u16, readable: bool, writable: bool) -> bool {
    match kind {
        0 => readable,
        1 => writable,
        2 => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_ranges() {
        assert_eq!(lock_range(6, -2, -2), Ok((2, 4)));
        assert_eq!(lock_range(0, 4, -5), Err(RangeError::Invalid));
        assert_eq!(lock_range(0, 0, 0), Ok((0, i64::MAX as usize)));
        assert_eq!(lock_range(i64::MAX, 1, 0), Err(RangeError::Overflow));
        assert_eq!(lock_range(0, i64::MAX, 1), Err(RangeError::Overflow));
        assert_eq!(lock_range(0, i64::MAX, 0), Err(RangeError::Invalid));
    }
    #[test]
    fn owners() {
        assert!(!conflicts(1, 1, true, true));
        assert!(conflicts(1, 2, true, true));
        assert!(!conflicts(1, 2, true, false));
        assert!(!conflicts(1, 2, false, true));
    }
    #[test]
    fn flags_and_layout() {
        assert!(!valid_open(true, true, false, false, true));
        assert!(valid_open(false, true, true, false, true));
        assert!(!valid_open(false, true, true, false, false));
        assert!(valid_open(false, false, true, true, false));
        assert!(!valid_stat_flags(REMOVE_DIR));
        assert!(empty_allowed(EMPTY_PATH | NOFOLLOW));
        let out = Stat64 {
            uid: 7,
            mode: 3,
            gid: 9,
            times: [[1, 2], [3, 4], [5, 6]],
            ..Default::default()
        }
        .x86_64();
        assert_eq!(&out[3..6], &[(7 << 32) | 3, 9, 0]);
        assert_eq!(&out[9..], &[1, 2, 3, 4, 5, 6, 0, 0, 0]);
    }
}
