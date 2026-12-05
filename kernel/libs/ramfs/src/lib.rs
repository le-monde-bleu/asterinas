// SPDX-License-Identifier: MPL-2.0

//! An in-memory filesystem for native applications.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::{collections::BTreeMap, string::String, vec::Vec};

/// An error from path resolution or a file operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidPath,
    NotFound,
    NotDirectory,
    NotFile,
    AlreadyExists,
    TooLarge,
    /// Growing the file's data buffer failed.
    NoMemory,
}

type Directory = BTreeMap<String, Node>;

enum Node {
    Directory(Directory),
    File(Vec<u8>),
}

/// A volatile filesystem with an initially empty root directory.
///
/// Operations accept absolute UTF-8 paths. Components must be nonempty and
/// at most 255 bytes, with no NUL, "." or "..". Paths may contain up to 64
/// components. Dropping the filesystem
/// discards its contents.
#[derive(Default)]
pub struct RamFs {
    root: Directory,
}

impl RamFs {
    /// Creates an empty filesystem.
    pub const fn new() -> Self {
        Self {
            root: BTreeMap::new(),
        }
    }

    /// Creates an empty directory under an existing parent.
    pub fn create_dir(&mut self, path: &str) -> Result<(), Error> {
        self.insert(path, Node::Directory(BTreeMap::new()))?;
        Ok(())
    }

    /// Creates a regular file under an existing parent. The path must be unused.
    pub fn create(&mut self, path: &str) -> Result<File<'_>, Error> {
        let Node::File(bytes) = self.insert(path, Node::File(Vec::new()))? else {
            unreachable!("insert returns the node it inserted");
        };
        Ok(File { bytes })
    }

    /// Opens a regular file, borrowing the filesystem for the handle's lifetime.
    pub fn open(&mut self, path: &str) -> Result<File<'_>, Error> {
        let (directory, name) = self.parent(path)?;
        match directory.get_mut(name).ok_or(Error::NotFound)? {
            Node::File(bytes) => Ok(File { bytes }),
            Node::Directory(_) => Err(Error::NotFile),
        }
    }

    /// Removes a regular file and releases its in-memory contents.
    pub fn remove_file(&mut self, path: &str) -> Result<(), Error> {
        let (directory, name) = self.parent(path)?;
        match directory.get(name) {
            Some(Node::File(_)) => {
                directory.remove(name);
                Ok(())
            }
            Some(Node::Directory(_)) => Err(Error::NotFile),
            None => Err(Error::NotFound),
        }
    }

    fn insert(&mut self, path: &str, node: Node) -> Result<&mut Node, Error> {
        let (directory, name) = self.parent(path)?;
        if directory.contains_key(name) {
            return Err(Error::AlreadyExists);
        }
        Ok(directory.entry(String::from(name)).or_insert(node))
    }

    fn parent<'a, 'p>(&'a mut self, path: &'p str) -> Result<(&'a mut Directory, &'p str), Error> {
        let path = path.strip_prefix('/').ok_or(Error::InvalidPath)?;
        let mut parts = path.split('/');
        if parts.clone().count() > 64
            || parts.clone().any(|part| {
                part.is_empty()
                    || matches!(part, "." | "..")
                    || part.len() > 255
                    || part.contains('\0')
            })
        {
            return Err(Error::InvalidPath);
        }
        let name = parts.next_back().ok_or(Error::InvalidPath)?;
        let mut directory = &mut self.root;
        for part in parts {
            match directory.get_mut(part).ok_or(Error::NotFound)? {
                Node::Directory(child) => directory = child,
                Node::File(_) => return Err(Error::NotDirectory),
            }
        }
        Ok((directory, name))
    }
}

/// A regular file in a volatile filesystem.
pub struct File<'a> {
    bytes: &'a mut Vec<u8>,
}

impl File<'_> {
    /// Reads at most the available bytes and leaves the rest of the buffer intact.
    pub fn read_at(&self, offset: usize, output: &mut [u8]) -> usize {
        let start = offset.min(self.bytes.len());
        let count = output.len().min(self.bytes.len() - start);
        output[..count].copy_from_slice(&self.bytes[start..start + count]);
        count
    }

    /// Writes the entire input. A gap before the write is filled with zeros.
    pub fn write_at(&mut self, offset: usize, input: &[u8]) -> Result<(), Error> {
        if input.is_empty() {
            return Ok(());
        }
        let end = offset
            .checked_add(input.len())
            .filter(|&end| end <= isize::MAX as usize)
            .ok_or(Error::TooLarge)?;
        if end > self.bytes.len() {
            self.bytes
                .try_reserve(end - self.bytes.len())
                .map_err(|_| Error::NoMemory)?;
            self.bytes.resize(end, 0);
        }
        self.bytes[offset..end].copy_from_slice(input);
        Ok(())
    }
}
