// SPDX-License-Identifier: MPL-2.0

//! Read-only access to regular files in the bootloader-supplied `newc` archive.

extern crate alloc;

use alloc::{io::Cursor, vec::Vec};

use cpio_decoder::{CpioDecoder, CpioEntry, FileMetadata, FileType};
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
    /// Hard-linked entries share the contents of their archive inode.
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
            if entry.metadata().nlink() > 1 {
                let key = inode_key(entry.metadata());
                return self.read_hard_link(key).map(Some);
            }
            return read_entry(&mut entry).map(Some);
        }
        Ok(None)
    }

    fn read_hard_link(&self, key: (u32, u32, u32)) -> Result<Vec<u8>, FileError> {
        let mut bytes = Vec::new();
        let mut archive = CpioDecoder::new(Cursor::new(self.0));
        while let Some(entry) = archive.next() {
            let mut entry = entry.map_err(|_| FileError::InvalidArchive)?;
            let metadata = entry.metadata();
            if metadata.file_type() == FileType::File
                && metadata.nlink() > 1
                && metadata.size() != 0
                && inode_key(metadata) == key
            {
                // A later data-bearing entry replaces data of the same archive inode.
                bytes = read_entry(&mut entry)?;
            }
        }
        Ok(bytes)
    }
}

fn inode_key(metadata: &FileMetadata) -> (u32, u32, u32) {
    (metadata.dev_maj(), metadata.dev_min(), metadata.ino())
}

fn read_entry(entry: &mut CpioEntry<'_, Cursor<&[u8]>>) -> Result<Vec<u8>, FileError> {
    let mut bytes = Vec::new();
    entry
        .read_all(&mut bytes)
        .map_err(|_| FileError::InvalidArchive)?;
    Ok(bytes)
}
