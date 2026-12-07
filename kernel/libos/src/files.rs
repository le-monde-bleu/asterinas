// SPDX-License-Identifier: MPL-2.0

//! File sources for statically linked applications.

#[cfg(feature = "ramfs")]
pub use aster_ramfs as ramfs;
pub use aster_readonly_files::{FileError, ReadOnlyFiles, StaticFiles};

#[cfg(feature = "files")]
mod boot;
#[cfg(feature = "virtiofs")]
pub mod virtiofs;
#[cfg(any(feature = "ramfs", feature = "ext2"))]
pub mod writable;

#[cfg(feature = "files")]
pub use aster_readonly_files::IndexedBootFiles;
#[cfg(feature = "files-tree")]
pub use aster_readonly_files::{ArchiveTree, Node, OpenFile, TreeError};
#[cfg(feature = "files")]
pub use boot::BootFiles;
