// SPDX-License-Identifier: MPL-2.0

//! Linux synchronization and mutation rules. The caller owns dirty data,
//! object lifetime, user access, policy limits and filesystem notifications.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyncMode {
    /// Data plus metadata needed to retrieve it.
    Data,
    /// Data and all associated metadata.
    Full,
}

/// The backend selects a route for a particular file or directory.
/// Volume synchronization includes any staged file batches.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Capability {
    Native,
    FullOnly,
    Volume,
    Volatile,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    File(SyncMode),
    Volume,
}

/// Never acknowledge an unsupported request or translate an I/O error to success.
pub fn synchronize<E>(
    intent: SyncMode,
    capability: Capability,
    unsupported: E,
    execute: impl FnOnce(Target) -> Result<(), E>,
) -> Result<(), E> {
    let target = match capability {
        Capability::Native => Target::File(intent),
        Capability::FullOnly => Target::File(SyncMode::Full),
        Capability::Volume => Target::Volume,
        Capability::Volatile => return Ok(()),
        Capability::Unsupported => return Err(unsupported),
    };
    execute(target)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LengthError {
    Negative,
    TooLarge,
}

/// Called before descriptor lookup. A negative off_t is never a huge file.
pub fn truncate_length(len: isize, limit: usize) -> Result<usize, LengthError> {
    let size = usize::try_from(len).map_err(|_| LengthError::Negative)?;
    if size > limit {
        return Err(LengthError::TooLarge);
    }
    Ok(size)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Removal {
    File,
    Directory,
}

pub fn removal(flags: u32) -> Option<Removal> {
    match flags {
        0 => Some(Removal::File),
        crate::path_lock::REMOVE_DIR => Some(Removal::Directory),
        _ => None,
    }
}

/// Only called after resolving the target of unlink("name/").
pub fn trailing_slash<E>(directory: bool, is_dir: E, not_dir: E) -> E {
    if directory { is_dir } else { not_dir }
}

/// Once detached, release table serialization before callbacks/destructors.
/// The caller decides whether a failed flush permits detachment in the first place.
pub fn retire<G, T>(guard: G, detached: T) {
    drop(guard);
    drop(detached);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dispatch_and_first_error() {
        for (cap, expected) in [
            (Capability::Native, Target::File(SyncMode::Data)),
            (Capability::FullOnly, Target::File(SyncMode::Full)),
            (Capability::Volume, Target::Volume),
        ] {
            assert_eq!(
                synchronize(SyncMode::Data, cap, 95, |t| {
                    assert_eq!(t, expected);
                    Err(5)
                }),
                Err(5)
            );
        }
        assert_eq!(
            synchronize(SyncMode::Full, Capability::Unsupported, 95, |_| panic!()),
            Err(95)
        );
        assert_eq!(
            synchronize(SyncMode::Data, Capability::Volatile, 95, |_| panic!()),
            Ok(())
        );
    }
    #[test]
    fn limits_and_removal() {
        assert_eq!(truncate_length(-1, 0), Err(LengthError::Negative));
        assert_eq!(truncate_length(8, 8), Ok(8));
        assert_eq!(truncate_length(9, 8), Err(LengthError::TooLarge));
        assert_eq!(removal(0), Some(Removal::File));
        assert_eq!(removal(0x200), Some(Removal::Directory));
        assert_eq!(removal(0x201), None);
        assert_eq!(trailing_slash(false, 21, 20), 20);
    }
    #[test]
    fn unlock_before_cleanup() {
        use core::cell::Cell;
        struct Check<'a>(&'a Cell<u8>, u8);
        impl Drop for Check<'_> {
            fn drop(&mut self) {
                assert_eq!(self.0.get(), self.1);
                self.0.set(self.1 + 1);
            }
        }
        let stage = Cell::new(0);
        retire(Check(&stage, 0), Check(&stage, 1));
        assert_eq!(stage.get(), 2);
    }
}
