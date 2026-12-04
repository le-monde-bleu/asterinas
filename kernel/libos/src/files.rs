// SPDX-License-Identifier: MPL-2.0

//! Read-only file sources for statically linked applications.

pub use aster_readonly_files::{FileError, ReadOnlyFiles, StaticFiles};

#[cfg(feature = "files")]
mod boot;

#[cfg(feature = "files")]
pub use aster_readonly_files::IndexedBootFiles;
#[cfg(feature = "files")]
pub use boot::BootFiles;
