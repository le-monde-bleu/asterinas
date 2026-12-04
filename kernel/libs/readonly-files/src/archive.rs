// SPDX-License-Identifier: MPL-2.0

//! Read-only access to regular files in a raw `newc` archive.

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

/// Identity of a hard-linked inode within a single archive.
pub type HardLinkId = (u32, u32, u32);

/// Kind of archive entry exposed by the indexed view.
#[derive(Clone, Copy)]
pub enum EntryKind {
    Directory,
    File { hard_link: Option<HardLinkId> },
    Other,
}

/// A read-only view of a raw, uncompressed `newc` archive.
pub struct Archive<'a>(&'a [u8]);

impl<'a> Archive<'a> {
    /// Opens trusted archive bytes without scanning the entries.
    ///
    /// The archive can describe arbitrary payload sizes. Callers should supply
    /// bootloader-provided data or a fixture prepared by a trusted producer.
    pub fn new(bytes: &'a [u8]) -> Result<Self, FileError> {
        if !bytes.starts_with(b"070701") {
            return Err(FileError::InvalidArchive);
        }
        Ok(Self(bytes))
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
            if validate_path(path).is_err() {
                let metadata = entry.metadata();
                if metadata.size() != 0
                    && let Some(id) = hard_link_key(metadata)
                {
                    linked.insert(id, read_entry(&mut entry)?);
                }
                continue;
            }
            let path_entry = paths.entry(String::from(path));
            let metadata = entry.metadata();
            let indexed_entry = if metadata.file_type() == FileType::Dir {
                IndexedEntry::Directory
            } else if metadata.file_type() != FileType::File {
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

    fn read_hard_link(&self, key: HardLinkId) -> Result<Vec<u8>, FileError> {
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
    linked: BTreeMap<HardLinkId, Vec<u8>>,
}

enum IndexedEntry {
    Regular(Vec<u8>),
    HardLink(HardLinkId),
    Directory,
    Other,
}

impl IndexedBootFiles {
    /// Enumerates canonical archive paths in lexical order.
    ///
    /// Nonregular entries remain visible as names so tree adapters can
    /// distinguish an absent parent from a recorded non-directory.
    pub fn entries(&self) -> impl Iterator<Item = (&str, EntryKind)> {
        self.paths.iter().map(|(path, entry)| {
            let kind = match entry {
                IndexedEntry::Directory => EntryKind::Directory,
                IndexedEntry::Regular(_) => EntryKind::File { hard_link: None },
                IndexedEntry::HardLink(id) => EntryKind::File {
                    hard_link: Some(*id),
                },
                IndexedEntry::Other => EntryKind::Other,
            };
            (path.as_str(), kind)
        })
    }

    /// Reports the number of file payload bytes owned by the index.
    pub fn payload_bytes(&self) -> usize {
        self.paths
            .values()
            .filter_map(|entry| match entry {
                IndexedEntry::Regular(bytes) => Some(bytes.len()),
                _ => None,
            })
            .sum::<usize>()
            + self.linked.values().map(Vec::len).sum::<usize>()
    }
}

impl ReadOnlyFiles for IndexedBootFiles {
    fn lookup(&self, path: &str) -> Result<Option<&[u8]>, FileError> {
        validate_path(path)?;
        match self.paths.get(path) {
            Some(IndexedEntry::Regular(bytes)) => Ok(Some(bytes)),
            Some(IndexedEntry::HardLink(key)) => {
                Ok(Some(self.linked.get(key).map_or(&[], Vec::as_slice)))
            }
            Some(IndexedEntry::Directory | IndexedEntry::Other) => Err(FileError::NotRegularFile),
            None => Ok(None),
        }
    }
}

fn archive_path(name: &str) -> &str {
    name.strip_prefix("./").unwrap_or(name)
}

fn hard_link_key(metadata: &FileMetadata) -> Option<HardLinkId> {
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

#[cfg(test)]
mod tests {
    use alloc::{format, vec};

    use super::*;

    fn add_entry(
        archive: &mut Vec<u8>,
        name: &str,
        inode: u32,
        mode: u32,
        links: u32,
        data: &[u8],
    ) {
        let fields = [
            inode,
            mode,
            0,
            0,
            links,
            0,
            data.len() as u32,
            0,
            0,
            0,
            0,
            name.len() as u32 + 1,
            0,
        ];
        archive.extend_from_slice(b"070701");
        for field in fields {
            archive.extend_from_slice(format!("{field:08x}").as_bytes());
        }
        archive.extend_from_slice(name.as_bytes());
        archive.push(0);
        archive.resize(archive.len().next_multiple_of(4), 0);
        archive.extend_from_slice(data);
        archive.resize(archive.len().next_multiple_of(4), 0);
    }

    #[test]
    fn scanned_and_indexed_views_agree() {
        let mut bytes = vec![];
        add_entry(&mut bytes, "./assets", 1, 0o40755, 2, b"");
        add_entry(&mut bytes, "assets/link", 2, 0o100644, 2, b"");
        add_entry(&mut bytes, "file", 2, 0o100644, 2, b"payload");
        add_entry(&mut bytes, "empty", 3, 0o100644, 1, b"");
        add_entry(&mut bytes, "TRAILER!!!", 0, 0, 1, b"");
        let archive = Archive::new(&bytes).unwrap();
        let index = archive.index().unwrap();

        for (path, expected) in [
            ("assets/link", Some(b"payload".as_slice())),
            ("file", Some(b"payload".as_slice())),
            ("empty", Some(b"".as_slice())),
            ("missing", None),
        ] {
            assert_eq!(archive.read(path).unwrap().as_deref(), expected);
            assert_eq!(index.lookup(path).unwrap(), expected);
        }
        assert_eq!(index.payload_bytes(), 7);
        assert!(matches!(
            index.lookup("assets"),
            Err(FileError::NotRegularFile)
        ));
        assert!(matches!(
            archive.read("../file"),
            Err(FileError::InvalidPath)
        ));
        assert!(matches!(
            index.lookup("../file"),
            Err(FileError::InvalidPath)
        ));
        let indexed: Vec<_> = index.entries().collect();
        assert!(matches!(indexed[0], ("assets", EntryKind::Directory)));
        assert!(matches!(
            indexed[1],
            (
                "assets/link",
                EntryKind::File {
                    hard_link: Some((0, 0, 2))
                }
            )
        ));
    }

    #[test]
    fn rejects_uncompressed_archive_with_a_missing_trailer() {
        let mut bytes = vec![];
        add_entry(&mut bytes, "file", 1, 0o100644, 1, b"data");
        assert!(matches!(
            Archive::new(&bytes).unwrap().index(),
            Err(FileError::InvalidArchive)
        ));
        assert!(matches!(
            Archive::new(b"not newc"),
            Err(FileError::InvalidArchive)
        ));
    }

    #[cfg(feature = "archive-tree")]
    #[test]
    fn tree_resolves_directories_hard_links_and_read_offsets() {
        use crate::ArchiveTree;

        let mut bytes = vec![];
        add_entry(&mut bytes, "assets/link", 2, 0o100644, 2, b"");
        add_entry(&mut bytes, "file", 2, 0o100644, 2, b"payload");
        add_entry(&mut bytes, "empty", 3, 0o100644, 1, b"");
        add_entry(&mut bytes, "symlink", 4, 0o120777, 1, b"file");
        add_entry(&mut bytes, "TRAILER!!!", 0, 0, 1, b"");
        let index = Archive::new(&bytes).unwrap().index().unwrap();
        let tree = ArchiveTree::new(index, 255).unwrap();

        let nodes = tree.nodes();
        let assets = nodes[0].child("assets").unwrap();
        let file = nodes[0].child("file").unwrap();
        assert_eq!(nodes[assets].parent_directory(), Some(0));
        assert_eq!(nodes[assets].child("link"), Some(file));
        assert_eq!(nodes[file].links(), 2);
        assert_eq!(nodes[file].parent_directory(), None);
        assert_eq!(nodes[file].file_size(), Some(7));

        let alias = tree.open("assets/link").unwrap().unwrap();
        let file = tree.open_node(file).unwrap().unwrap();
        assert_eq!(alias.read_at(3), b"load");
        assert_eq!(alias.read_at(0).as_ptr(), file.read_at(0).as_ptr());
        assert!(file.read_at(7).is_empty());
        assert!(file.read_at(usize::MAX).is_empty());
        assert!(tree.open("empty").unwrap().unwrap().read_at(0).is_empty());
        assert!(tree.open("missing").unwrap().is_none());
        assert!(tree.open("symlink").unwrap().is_none());
        assert!(matches!(
            tree.open("assets"),
            Err(FileError::NotRegularFile)
        ));
        assert!(matches!(tree.open("../file"), Err(FileError::InvalidPath)));
    }

    #[cfg(feature = "archive-tree")]
    #[test]
    fn tree_rejects_non_directory_ancestors_and_overlong_names() {
        use crate::{ArchiveTree, TreeError};

        let mut bytes = vec![];
        add_entry(&mut bytes, "link", 1, 0o120777, 1, b"target");
        add_entry(&mut bytes, "link/child", 2, 0o100644, 1, b"payload");
        add_entry(&mut bytes, "TRAILER!!!", 0, 0, 1, b"");
        let archive = Archive::new(&bytes).unwrap();
        assert!(matches!(
            ArchiveTree::new(archive.index().unwrap(), 255),
            Err(TreeError::InvalidAncestor)
        ));
        assert!(matches!(
            ArchiveTree::new(archive.index().unwrap(), 3),
            Err(TreeError::NameTooLong)
        ));
    }
}
