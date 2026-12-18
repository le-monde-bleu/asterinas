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
    /// Allocating storage to grow the file failed.
    NoMemory,
}

type Directory = BTreeMap<String, Node>;
type FileData = Arc<Mutex<FileContents>>;

// Limit data allocations to one 4 KiB page, even for large files.
const CHUNK_SIZE: usize = 4096;

/// Dense file contents with full chunks followed by a possibly short tail.
#[derive(Default)]
struct FileContents {
    len: usize,
    chunks: Vec<Vec<u8>>,
}

impl FileContents {
    fn resize(&mut self, len: usize) -> Result<(), Error> {
        let chunk_count = len.div_ceil(CHUNK_SIZE);
        if len > self.len {
            self.grow(len, chunk_count)?;
        } else {
            self.chunks.truncate(chunk_count);
            if let Some(last) = self.chunks.last_mut() {
                last.truncate(len - (chunk_count - 1) * CHUNK_SIZE);
            }
        }
        self.len = len;
        Ok(())
    }

    fn grow(&mut self, len: usize, chunk_count: usize) -> Result<(), Error> {
        let old_count = self.chunks.len();
        let mut new_chunks = Vec::new();
        new_chunks
            .try_reserve_exact(chunk_count - old_count)
            .map_err(|_| Error::NoMemory)?;
        for index in old_count..chunk_count {
            let size = (len - index * CHUNK_SIZE).min(CHUNK_SIZE);
            let mut chunk = Vec::new();
            chunk.try_reserve_exact(size).map_err(|_| Error::NoMemory)?;
            chunk.resize(size, 0);
            new_chunks.push(chunk);
        }
        // Prepare the replacement tail before changing the live index.
        let mut tail = None;
        let mut tail_size = 0;
        if let Some(chunk) = old_count
            .checked_sub(1)
            .and_then(|index| self.chunks.get(index))
        {
            tail_size = (len - (old_count - 1) * CHUNK_SIZE).min(CHUNK_SIZE);
            if tail_size > chunk.capacity() {
                let capacity = (chunk.capacity() * 2).clamp(tail_size, CHUNK_SIZE);
                let mut replacement = Vec::new();
                replacement
                    .try_reserve_exact(capacity)
                    .map_err(|_| Error::NoMemory)?;
                replacement.extend_from_slice(chunk);
                tail = Some(replacement);
            }
        }
        self.chunks
            .try_reserve(chunk_count - old_count)
            .map_err(|_| Error::NoMemory)?;
        if let Some(chunk) = self.chunks.last_mut() {
            if let Some(replacement) = tail {
                *chunk = replacement;
            }
            chunk.resize(tail_size, 0);
        }
        self.chunks.extend(new_chunks);
        Ok(())
    }

    fn read_at(&self, offset: usize, output: &mut [u8]) -> usize {
        let count = output.len().min(self.len.saturating_sub(offset));
        let mut copied = 0;
        while copied < count {
            let pos = offset + copied;
            let start = pos % CHUNK_SIZE;
            let len = (count - copied).min(CHUNK_SIZE - start);
            let chunk = &self.chunks[pos / CHUNK_SIZE];
            output[copied..copied + len].copy_from_slice(&chunk[start..start + len]);
            copied += len;
        }
        count
    }

    fn write_at(&mut self, offset: usize, input: &[u8], end: usize) -> Result<(), Error> {
        if end > self.len {
            self.resize(end)?;
        }
        let mut copied = 0;
        while copied < input.len() {
            let pos = offset + copied;
            let start = pos % CHUNK_SIZE;
            let len = (input.len() - copied).min(CHUNK_SIZE - start);
            let chunk = &mut self.chunks[pos / CHUNK_SIZE];
            chunk[start..start + len].copy_from_slice(&input[copied..copied + len]);
            copied += len;
        }
        Ok(())
    }
}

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
        let data = Arc::new(Mutex::new(FileContents::default()));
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

    fn unlink_file(&mut self, path: &str) -> Result<(), Error> {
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

    /// Removes the name, allowing open handles to keep accessing the file.
    pub fn unlink_file(&self, path: &str) -> Result<(), Error> {
        self.filesystem.lock().unlink_file(path)
    }

    /// Returns `Busy` while any handle to the file is open.
    pub fn remove_file(&self, path: &str) -> Result<(), Error> {
        self.filesystem.lock().remove_file(path)
    }
}

/// A regular file in a volatile filesystem.
#[derive(Clone)]
pub struct File<'a> {
    data: FileData,
    mount: PhantomData<&'a ()>,
}

impl File<'static> {
    /// Allocate storage without registering a second path. A provider using
    /// this API owns the only directory and publishes data and metadata together.
    pub fn anonymous() -> Self {
        Self::new(Arc::new(Mutex::new(FileContents::default())))
    }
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
        self.data.lock().len
    }

    /// Changes the length, filling any newly visible bytes with zeros.
    pub fn set_len(&mut self, size: usize) -> Result<(), Error> {
        if size > isize::MAX as usize {
            return Err(Error::TooLarge);
        }
        self.data.lock().resize(size)
    }

    /// Reads at most the available bytes and leaves the rest of the buffer intact.
    pub fn read_at(&self, offset: usize, output: &mut [u8]) -> usize {
        self.data.lock().read_at(offset, output)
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
        self.data.lock().write_at(offset, input, end)
    }
}

#[cfg(test)]
mod tests {
    use super::{CHUNK_SIZE, Error, RamFs, SharedRamFs};

    #[test]
    fn unlink_preserves_open_file_and_allows_recreation() {
        let fs = SharedRamFs::new();
        let mut original = fs.create("/journal").unwrap();
        original.write_at(0, b"old").unwrap();

        assert_eq!(fs.remove_file("/journal"), Err(Error::Busy));
        fs.unlink_file("/journal").unwrap();
        assert!(matches!(fs.open("/journal"), Err(Error::NotFound)));

        let mut replacement = fs.create("/journal").unwrap();
        replacement.write_at(0, b"new").unwrap();
        let mut data = [0; 3];
        assert_eq!(original.read_at(0, &mut data), 3);
        assert_eq!(&data, b"old");
        assert_eq!(replacement.read_at(0, &mut data), 3);
        assert_eq!(&data, b"new");
    }

    #[test]
    fn truncation_clears_data_across_chunk_boundaries() {
        let mut fs = RamFs::new();
        let mut file = fs.create("/file").unwrap();
        file.write_at(CHUNK_SIZE - 2, b"abcdef").unwrap();

        let mut bytes = [0xff; 8];
        assert_eq!(file.read_at(CHUNK_SIZE - 4, &mut bytes), 8);
        assert_eq!(&bytes, b"\0\0abcdef");

        file.set_len(CHUNK_SIZE + 1).unwrap();
        assert_eq!(file.read_at(CHUNK_SIZE - 2, &mut bytes), 3);
        assert_eq!(&bytes[..3], b"abc");
        file.set_len(3 * CHUNK_SIZE + 1).unwrap();
        assert_eq!(file.read_at(CHUNK_SIZE - 2, &mut bytes), 8);
        assert_eq!(&bytes, b"abc\0\0\0\0\0");

        file.set_len(0).unwrap();
        file.write_at(2 * CHUNK_SIZE + 1, b"z").unwrap();
        assert_eq!(file.read_at(2 * CHUNK_SIZE, &mut bytes), 2);
        assert_eq!(&bytes[..2], b"\0z");
    }
}
