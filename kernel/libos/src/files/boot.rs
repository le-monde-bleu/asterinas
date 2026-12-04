// SPDX-License-Identifier: MPL-2.0

extern crate alloc;

use alloc::vec::Vec;

use aster_readonly_files::{Archive, FileError, IndexedBootFiles};

/// A read-only view of the bootloader-supplied raw archive.
pub struct BootFiles(Archive<'static>);

impl BootFiles {
    /// Opens the uncompressed `newc` initramfs supplied at boot.
    pub fn open() -> Result<Self, FileError> {
        let bytes = ostd::boot::boot_info()
            .initramfs
            .ok_or(FileError::MissingArchive)?;
        Ok(Self(Archive::new(bytes)?))
    }

    /// Reads a regular file by scanning the archive.
    pub fn read(&self, path: &str) -> Result<Option<Vec<u8>>, FileError> {
        self.0.read(path)
    }

    /// Builds an index for repeated borrowed lookups.
    pub fn index(&self) -> Result<IndexedBootFiles, FileError> {
        self.0.index()
    }
}
