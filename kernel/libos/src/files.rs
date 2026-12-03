// SPDX-License-Identifier: MPL-2.0

//! Read-only access to regular files in the bootloader-supplied `newc` archive.

extern crate alloc;

use alloc::{io::Cursor, vec::Vec};

use cpio_decoder::{CpioDecoder, FileType};
use lending_iterator::LendingIterator;

/// An error accessing the boot archive or one of its entries.
#[derive(Debug)]
pub enum FileError {
    MissingArchive,
    InvalidPath,
    NotRegularFile,
    InvalidArchive,
}

/// A read-only view of the trusted boot archive.
pub struct BootFiles(&'static [u8]);

impl BootFiles {
    /// Opens the raw, uncompressed `newc` initramfs supplied at boot.
    pub fn open() -> Result<Self, FileError> {
        let archive = ostd::boot::boot_info()
            .initramfs
            .ok_or(FileError::MissingArchive)?;
        Ok(Self(archive))
    }

    /// Reads the first regular file at a canonical relative path.
    ///
    /// Each lookup scans the archive from the beginning. A missing entry returns `None`.
    pub fn read(&self, path: &str) -> Result<Option<Vec<u8>>, FileError> {
        if path.split('/').any(|part| matches!(part, "" | "." | "..")) || path.contains('\0') {
            return Err(FileError::InvalidPath);
        }

        let mut archive = CpioDecoder::new(Cursor::new(self.0));
        while let Some(entry) = archive.next() {
            let mut entry = entry.map_err(|_| FileError::InvalidArchive)?;
            if entry.name().strip_prefix("./").unwrap_or(entry.name()) != path {
                continue;
            }
            if entry.metadata().file_type() != FileType::File {
                return Err(FileError::NotRegularFile);
            }
            let mut bytes = Vec::new();
            entry
                .read_all(&mut bytes)
                .map_err(|_| FileError::InvalidArchive)?;
            return Ok(Some(bytes));
        }
        Ok(None)
    }
}
