// SPDX-License-Identifier: MPL-2.0

//! Read-only file sources for statically linked applications.

#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(feature = "archive", feature(alloc_io))]

#[cfg(feature = "archive")]
mod archive;
#[cfg(feature = "archive-tree")]
mod tree;

#[cfg(feature = "archive")]
pub use archive::{Archive, EntryKind, HardLinkId, IndexedBootFiles};
#[cfg(feature = "archive-tree")]
pub use tree::{ArchiveTree, Node, OpenFile, TreeError};

/// An error accessing a read-only file source or one of its entries.
#[derive(Debug)]
pub enum FileError {
    MissingArchive,
    InvalidPath,
    NotRegularFile,
    InvalidArchive,
}

/// A source of regular files addressed by canonical relative paths.
pub trait ReadOnlyFiles {
    /// Borrows the contents of a file. An absent entry returns `None`.
    ///
    /// Paths must have nonempty components other than `.` and `..` and may
    /// not contain null bytes. A noncanonical path returns
    /// [`FileError::InvalidPath`]. An existing nonregular record returns
    /// [`FileError::NotRegularFile`].
    fn lookup(&self, path: &str) -> Result<Option<&[u8]>, FileError>;
}

/// A file source backed by a table of embedded path and content pairs.
pub struct StaticFiles<'a> {
    entries: &'a [(&'a str, &'a [u8])],
}

impl<'a> StaticFiles<'a> {
    /// Creates a source from canonical paths, using the first occurrence of a path.
    pub const fn new(entries: &'a [(&'a str, &'a [u8])]) -> Self {
        Self { entries }
    }
}

impl ReadOnlyFiles for StaticFiles<'_> {
    fn lookup(&self, path: &str) -> Result<Option<&[u8]>, FileError> {
        validate_path(path)?;
        Ok(self
            .entries
            .iter()
            .find_map(|(name, bytes)| (*name == path).then_some(*bytes)))
    }
}

fn validate_path(path: &str) -> Result<(), FileError> {
    if path.split('/').any(|part| matches!(part, "" | "." | "..")) || path.contains('\0') {
        return Err(FileError::InvalidPath);
    }
    Ok(())
}
