// SPDX-License-Identifier: MPL-2.0

//! Read-only access to regular files in the bootloader-supplied `newc` archive.

extern crate alloc;

use alloc::{
    collections::{BTreeMap, btree_map::Entry},
    io::Cursor,
    string::String,
    vec::Vec,
};

use cpio_decoder::{CpioDecoder, CpioEntry, FileMetadata, FileType};
use lending_iterator::LendingIterator;

use super::{FileError, ReadOnlyFiles, validate_path};

type InodeKey = (u32, u32, u32);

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
        validate_path(path)?;

        let mut archive = CpioDecoder::new(Cursor::new(self.0));
        while let Some(entry) = archive.next() {
            let mut entry = entry.map_err(|_| FileError::InvalidArchive)?;
            if archive_path(entry.name()) != path {
                continue;
            }
            if entry.metadata().file_type() != FileType::File {
                return Err(FileError::NotRegularFile);
            }
            if let Some(key) = hard_link_key(entry.metadata()) {
                return self.read_hard_link(key).map(Some);
            }
            return read_entry(&mut entry).map(Some);
        }
        Ok(None)
    }

    /// Indexes the archive once for repeated borrowed lookups.
    ///
    /// Copies file contents at startup and keeps one buffer per hard-linked inode.
    /// The first record for each path determines its type. A hard link uses
    /// the last data-bearing record for its archive inode.
    pub fn index(&self) -> Result<IndexedBootFiles, FileError> {
        let mut paths = BTreeMap::new();
        let mut linked = BTreeMap::new();
        let mut archive = CpioDecoder::new(Cursor::new(self.0));
        while let Some(entry) = archive.next() {
            let mut entry = entry.map_err(|_| FileError::InvalidArchive)?;
            let path = archive_path(entry.name());
            let path_entry = paths.entry(String::from(path));
            let metadata = entry.metadata();
            let indexed_entry = if metadata.file_type() != FileType::File {
                IndexedEntry::Other
            } else if let Some(key) = hard_link_key(metadata) {
                if metadata.size() != 0 {
                    linked.insert(key, read_entry(&mut entry)?);
                }
                IndexedEntry::HardLink(key)
            } else if matches!(&path_entry, Entry::Vacant(_)) {
                IndexedEntry::Regular(read_entry(&mut entry)?)
            } else {
                continue;
            };
            path_entry.or_insert(indexed_entry);
        }
        Ok(IndexedBootFiles { paths, linked })
    }

    fn read_hard_link(&self, key: InodeKey) -> Result<Vec<u8>, FileError> {
        let mut bytes = Vec::new();
        let mut archive = CpioDecoder::new(Cursor::new(self.0));
        while let Some(entry) = archive.next() {
            let mut entry = entry.map_err(|_| FileError::InvalidArchive)?;
            let metadata = entry.metadata();
            if metadata.size() != 0 && hard_link_key(metadata) == Some(key) {
                // A later data-bearing entry replaces data of the same archive inode.
                bytes = read_entry(&mut entry)?;
            }
        }
        Ok(bytes)
    }
}

/// In-memory index of regular files and hard links in a boot archive.
pub struct IndexedBootFiles {
    paths: BTreeMap<String, IndexedEntry>,
    linked: BTreeMap<InodeKey, Vec<u8>>,
}

enum IndexedEntry {
    Regular(Vec<u8>),
    HardLink(InodeKey),
    Other,
}

impl ReadOnlyFiles for IndexedBootFiles {
    fn lookup(&self, path: &str) -> Result<Option<&[u8]>, FileError> {
        validate_path(path)?;
        match self.paths.get(path) {
            Some(IndexedEntry::Regular(bytes)) => Ok(Some(bytes)),
            Some(IndexedEntry::HardLink(key)) => {
                Ok(Some(self.linked.get(key).map_or(&[], Vec::as_slice)))
            }
            Some(IndexedEntry::Other) => Err(FileError::NotRegularFile),
            None => Ok(None),
        }
    }
}

fn archive_path(name: &str) -> &str {
    name.strip_prefix("./").unwrap_or(name)
}

fn hard_link_key(metadata: &FileMetadata) -> Option<InodeKey> {
    (metadata.file_type() == FileType::File && metadata.nlink() > 1)
        .then(|| (metadata.dev_maj(), metadata.dev_min(), metadata.ino()))
}

fn read_entry(entry: &mut CpioEntry<'_, Cursor<&[u8]>>) -> Result<Vec<u8>, FileError> {
    let mut bytes = Vec::new();
    entry
        .read_all(&mut bytes)
        .map_err(|_| FileError::InvalidArchive)?;
    Ok(bytes)
}
