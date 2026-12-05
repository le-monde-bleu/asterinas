// SPDX-License-Identifier: MPL-2.0

//! An in-memory filesystem for native applications.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::{collections::BTreeMap, string::String, sync::Arc, vec::Vec};
use core::marker::PhantomData;

use spin::Mutex;

/// An error from path resolution or a file operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidPath,
    NotFound,
    NotDirectory,
    NotFile,
    AlreadyExists,
    Busy,
    TooLarge,
    /// Growing the file's data buffer failed.
    NoMemory,
}

type Directory = BTreeMap<String, Node>;
type FileData = Arc<Mutex<Vec<u8>>>;

enum Node {
    Directory(Directory),
    File(FileData),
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
        Ok(File::new(self.create_data(path)?))
    }

    fn create_data(&mut self, path: &str) -> Result<FileData, Error> {
        let data = Arc::new(Mutex::new(Vec::new()));
        let Node::File(data) = self.insert(path, Node::File(data))? else {
            unreachable!("insert returns the node it inserted");
        };
        Ok(data.clone())
    }

    /// Opens a regular file, borrowing the filesystem for the handle's lifetime.
    pub fn open(&mut self, path: &str) -> Result<File<'_>, Error> {
        Ok(File::new(self.open_data(path)?))
    }

    fn open_data(&mut self, path: &str) -> Result<FileData, Error> {
        let (directory, name) = self.parent(path)?;
        match directory.get(name).ok_or(Error::NotFound)? {
            Node::File(data) => Ok(data.clone()),
            Node::Directory(_) => Err(Error::NotFile),
        }
    }

    /// Removes a regular file and releases its in-memory contents.
    pub fn remove_file(&mut self, path: &str) -> Result<(), Error> {
        let (directory, name) = self.parent(path)?;
        match directory.get(name) {
            Some(Node::File(data)) if Arc::strong_count(data) != 1 => Err(Error::Busy),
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

/// An in-memory filesystem that permits multiple open files at the same time.
#[derive(Default)]
pub struct SharedRamFs {
    filesystem: Mutex<RamFs>,
}

impl SharedRamFs {
    pub const fn new() -> Self {
        Self {
            filesystem: Mutex::new(RamFs::new()),
        }
    }

    pub fn create_dir(&self, path: &str) -> Result<(), Error> {
        self.filesystem.lock().create_dir(path)
    }

    pub fn create(&self, path: &str) -> Result<File<'_>, Error> {
        Ok(File::new(self.filesystem.lock().create_data(path)?))
    }

    pub fn open(&self, path: &str) -> Result<File<'_>, Error> {
        Ok(File::new(self.filesystem.lock().open_data(path)?))
    }

    /// Returns `Busy` while any handle to the file is open.
    pub fn remove_file(&self, path: &str) -> Result<(), Error> {
        self.filesystem.lock().remove_file(path)
    }
}

/// A regular file in a volatile filesystem.
pub struct File<'a> {
    data: FileData,
    mount: PhantomData<&'a ()>,
}

impl File<'_> {
    fn new(data: FileData) -> Self {
        Self {
            data,
            mount: PhantomData,
        }
    }

    /// Returns the current length in bytes.
    pub fn size(&self) -> usize {
        self.data.lock().len()
    }

    /// Changes the length, filling any newly visible bytes with zeros.
    pub fn set_len(&mut self, size: usize) -> Result<(), Error> {
        if size > isize::MAX as usize {
            return Err(Error::TooLarge);
        }
        let mut bytes = self.data.lock();
        let additional = size.saturating_sub(bytes.len());
        bytes.try_reserve(additional).map_err(|_| Error::NoMemory)?;
        bytes.resize(size, 0);
        Ok(())
    }

    /// Reads at most the available bytes and leaves the rest of the buffer intact.
    pub fn read_at(&self, offset: usize, output: &mut [u8]) -> usize {
        let bytes = self.data.lock();
        let start = offset.min(bytes.len());
        let count = output.len().min(bytes.len() - start);
        output[..count].copy_from_slice(&bytes[start..start + count]);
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
        let mut bytes = self.data.lock();
        if end > bytes.len() {
            let additional = end - bytes.len();
            bytes.try_reserve(additional).map_err(|_| Error::NoMemory)?;
            bytes.resize(end, 0);
        }
        bytes[offset..end].copy_from_slice(input);
        Ok(())
    }
}
