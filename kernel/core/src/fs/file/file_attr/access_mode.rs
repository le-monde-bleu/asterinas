// SPDX-License-Identifier: MPL-2.0

use aster_open_file::Access;
use aster_rights::Rights;

use crate::prelude::*;

#[expect(non_camel_case_types)]
#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AccessMode {
    /// Read only
    O_RDONLY = 0,
    /// Write only
    O_WRONLY = 1,
    /// Read write
    O_RDWR = 2,
}

impl From<AccessMode> for Access {
    fn from(mode: AccessMode) -> Self {
        match mode {
            AccessMode::O_RDONLY => Self::Read,
            AccessMode::O_WRONLY => Self::Write,
            AccessMode::O_RDWR => Self::ReadWrite,
        }
    }
}

impl From<Access> for AccessMode {
    fn from(mode: Access) -> Self {
        match mode {
            Access::Read => Self::O_RDONLY,
            Access::Write => Self::O_WRONLY,
            Access::ReadWrite => Self::O_RDWR,
        }
    }
}

impl AccessMode {
    pub(crate) fn is_readable(&self) -> bool {
        Access::from(*self).readable()
    }

    pub(crate) fn is_writable(&self) -> bool {
        Access::from(*self).writable()
    }

    pub(crate) fn from_u32(flags: u32) -> Result<Self> {
        Access::from_flags(flags as usize)
            .map(Self::from)
            .ok_or_else(|| errno!(EINVAL, "the bits are not a valid access mode"))
    }
}

impl From<Rights> for AccessMode {
    fn from(rights: Rights) -> Self {
        match (
            rights.contains(Rights::READ),
            rights.contains(Rights::WRITE),
        ) {
            (true, true) => AccessMode::O_RDWR,
            (true, false) => AccessMode::O_RDONLY,
            (false, true) => AccessMode::O_WRONLY,
            // The file is opened with `O_PATH`. We follow Linux to report `O_RDONLY` here (e.g.,
            // in `/proc/[pid]/fdinfo/[n]`).
            (false, false) => AccessMode::O_RDONLY,
        }
    }
}

impl From<AccessMode> for Rights {
    fn from(access_mode: AccessMode) -> Rights {
        match access_mode {
            AccessMode::O_RDONLY => Rights::READ,
            AccessMode::O_WRONLY => Rights::WRITE,
            AccessMode::O_RDWR => Rights::READ | Rights::WRITE,
        }
    }
}
