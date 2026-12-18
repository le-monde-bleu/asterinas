// SPDX-License-Identifier: MPL-2.0

use alloc::{collections::BTreeMap, string::String};

use ostd::sync::Mutex;

use super::{Error, Ext2, File, Result, edit::PreparedEdit, edit_file_write};

/// An exclusive ext2 mount with independently live, inode-bound file handles.
///
/// Operations serialize per mount and may sleep. Removing an open file
/// returns an error until its last handle is dropped.
pub struct SharedExt2 {
    state: Mutex<State>,
}

struct State {
    volume: Ext2,
    open_files: BTreeMap<usize, usize>,
    pending: Option<PendingCreate>,
    closed: bool,
}

struct PendingCreate {
    path: String,
    ino: usize,
    mode: u16,
    time: u32,
    edit: PreparedEdit,
}

impl State {
    fn check_mounted(&self) -> Result<()> {
        if self.closed {
            Err(Error::InvalidVolume)
        } else if self.volume.poisoned {
            Err(Error::Io)
        } else {
            Ok(())
        }
    }

    fn publish_create(&mut self) -> Result<()> {
        let Some(pending) = &self.pending else {
            return Ok(());
        };
        let status = pending
            .edit
            .clone()
            .resume(&mut self.volume)?
            .commit(pending.time);
        self.finish_create(status)
    }

    fn finish_create(&mut self, status: Result<()>) -> Result<()> {
        if status.is_ok() || self.volume.poisoned {
            self.pending = None;
        }
        status
    }
}

impl SharedExt2 {
    pub fn new(volume: Ext2) -> Self {
        Self {
            state: Mutex::new(State {
                volume,
                open_files: BTreeMap::new(),
                pending: None,
                closed: false,
            }),
        }
    }

    pub fn open(&self, path: &str) -> Result<SharedFile<'_>> {
        let mut state = self.state.lock();
        state.check_mounted()?;
        let ino = match &state.pending {
            Some(pending) if pending.path == path => pending.ino,
            _ => state.volume.lookup_regular_file(path)?,
        };
        Ok(self.register(&mut state, ino))
    }

    pub fn create(&self, path: &str, unix_time_secs: u32) -> Result<SharedFile<'_>> {
        self.create_with_permissions(path, 0o600, unix_time_secs)
    }

    /// Exclusively creates a regular file with the supplied permission bits.
    pub fn create_with_permissions(
        &self,
        path: &str,
        permissions: u16,
        unix_time_secs: u32,
    ) -> Result<SharedFile<'_>> {
        let mut state = self.state.lock();
        state.check_mounted()?;
        state.publish_create()?;
        let ino = state
            .volume
            .create_regular_file(path, permissions, unix_time_secs)?;
        Ok(self.register(&mut state, ino))
    }

    /// Reserves an inode and directory space and exposes the file immediately.
    ///
    /// The first write can publish the creation with its data. Sync, a conflicting
    /// mutation, or orderly unmount publishes the creation on its own if needed.
    /// Only one prepared creation can own the next mutation of this mount.
    pub fn create_deferred(
        &self,
        path: &str,
        permissions: u16,
        unix_time_secs: u32,
    ) -> Result<SharedFile<'_>> {
        let mut state = self.state.lock();
        state.check_mounted()?;
        if state
            .pending
            .as_ref()
            .is_some_and(|pending| pending.path == path)
        {
            return Err(Error::AlreadyExists);
        }
        state.publish_create()?;
        let (edit, ino) =
            state
                .volume
                .edit_create_regular_file(path, permissions, unix_time_secs)?;
        let mode = edit.inode(ino)?.mode();
        let pending = PendingCreate {
            path: String::from(path),
            ino,
            mode,
            time: unix_time_secs,
            edit: edit.prepare(),
        };
        state.pending = Some(pending);
        Ok(self.register(&mut state, ino))
    }

    pub fn remove_file(&self, path: &str, unix_time_secs: u32) -> Result<()> {
        let mut state = self.state.lock();
        state.check_mounted()?;
        if let Some(pending) = &state.pending
            && pending.path == path
            && state.open_files.contains_key(&pending.ino)
        {
            return Err(Error::Busy);
        }
        state.publish_create()?;
        let State {
            volume, open_files, ..
        } = &mut *state;
        volume.remove_regular_file(path, unix_time_secs, |ino| open_files.contains_key(&ino))
    }

    /// Create one child of the root. Directory removal is not supported.
    pub fn mkdir_root(&self, path: &str, mode: u16, time: u32) -> Result<()> {
        let (parent, name) = super::split_path(path)?;
        if !parent.is_empty() { return Err(Error::Unsupported); }
        let mut state = self.state.lock();
        state.check_mounted()?;
        state.publish_create()?;
        state.volume.writable()?;
        super::edit::Edit::new(&mut state.volume)?.mkdir(name, mode, time)
    }

    /// Return the stable inode and permissions of one root child directory.
    pub fn child_directory(&self, path: &str) -> Result<(usize, u16)> {
        let (parent, _) = super::split_path(path)?;
        if !parent.is_empty() { return Err(Error::Unsupported); }
        let mut state = self.state.lock();
        state.check_mounted()?;
        let edit = super::edit::Edit::new(&mut state.volume)?;
        let (ino, dir) = edit.directory_with_id(&path[1..])?;
        Ok((ino, dir.mode()))
    }

    /// Move a regular file, with optional replacement of a closed
    /// regular file if the destination exists. Source handles pin the inode.
    pub fn rename_file(&self, source: &str, destination: &str, unix_time_secs: u32) -> Result<()> {
        let mut state = self.state.lock();
        state.check_mounted()?;
        state.publish_create()?;
        let State {
            volume, open_files, ..
        } = &mut *state;
        volume.rename_regular_file(source, destination, unix_time_secs, |ino| {
            open_files.contains_key(&ino)
        })
    }

    pub fn sync(&self) -> Result<()> {
        let mut state = self.state.lock();
        state.check_mounted()?;
        state.publish_create()?;
        state.volume.sync()
    }

    /// Releases the mount after its borrowed file handles have been dropped.
    pub fn unmount(self) -> Result<()> {
        self.finish()
    }

    /// Finishes a mount kept in static storage after all handles are closed.
    pub fn finish(&self) -> Result<()> {
        let mut state = self.state.lock();
        if state.closed {
            return Ok(());
        }
        if !state.open_files.is_empty() {
            return Err(Error::Busy);
        }
        state.check_mounted()?;
        state.publish_create()?;
        state.volume.finish_unmount()?;
        state.closed = true;
        Ok(())
    }

    fn register(&self, state: &mut State, ino: usize) -> SharedFile<'_> {
        *state.open_files.entry(ino).or_default() += 1;
        SharedFile { mount: self, ino }
    }
}

/// A regular file pinned to its inode until the handle is dropped.
pub struct SharedFile<'a> {
    mount: &'a SharedExt2,
    ino: usize,
}

/// Metadata visible through a pinned regular file.
pub struct FileMetadata {
    pub inode: usize,
    pub mode: u16,
    pub size: usize,
    pub links: u16,
}

impl SharedFile<'_> {
    pub fn inode(&self) -> usize {
        self.ino
    }

    /// Checks whether a caller may still serve cached reads for this file.
    pub fn check_readable(&self) -> Result<()> {
        self.mount.state.lock().check_mounted()
    }

    pub fn metadata(&self) -> Result<FileMetadata> {
        let mut state = self.mount.state.lock();
        state.check_mounted()?;
        if let Some(pending) = &state.pending
            && pending.ino == self.ino
        {
            return Ok(FileMetadata {
                inode: self.ino,
                mode: pending.mode,
                size: 0,
                links: 1,
            });
        }
        let edit = super::Edit::new(&mut state.volume)?;
        let inode = edit.inode(self.ino)?;
        Ok(FileMetadata {
            inode: self.ino,
            mode: inode.mode(),
            size: inode.size(),
            links: inode.links(),
        })
    }

    pub fn set_permissions(&self, permissions: u16, unix_time_secs: u32) -> Result<()> {
        let mut state = self.mount.state.lock();
        state.volume.writable()?;
        if let Some(pending) = &state.pending
            && pending.ino == self.ino
            && pending.mode & 0o7777 == permissions & 0o7777
        {
            return Ok(());
        }
        state.publish_create()?;
        let mut edit = super::Edit::new(&mut state.volume)?;
        let mut inode = edit.load_inode_for_update(self.ino)?;
        if inode.mode() & 0o7777 == permissions & 0o7777 {
            return Ok(());
        }
        inode.set_permissions(permissions, unix_time_secs);
        edit.save_inode(self.ino, &inode)?;
        edit.commit(unix_time_secs)
    }

    pub fn size(&mut self) -> Result<usize> {
        Ok(self.metadata()?.size)
    }

    pub fn sync(&self) -> Result<()> {
        self.mount.sync()
    }

    /// Publishes a reserved creation for this file even if it is still empty.
    pub fn flush_creation(&self) -> Result<()> {
        let mut state = self.mount.state.lock();
        if state
            .pending
            .as_ref()
            .is_some_and(|pending| pending.ino == self.ino)
        {
            state.check_mounted()?;
            state.publish_create()?;
        }
        Ok(())
    }

    pub fn set_len(&mut self, size: usize, unix_time_secs: u32) -> Result<()> {
        let mut state = self.mount.state.lock();
        state.check_mounted()?;
        state.publish_create()?;
        File {
            volume: &mut state.volume,
            ino: self.ino,
        }
        .set_len(size, unix_time_secs)
    }

    pub fn read_at(&mut self, offset: usize, output: &mut [u8]) -> Result<usize> {
        let mut state = self.mount.state.lock();
        state.check_mounted()?;
        if state
            .pending
            .as_ref()
            .is_some_and(|pending| pending.ino == self.ino)
        {
            return Ok(0);
        }
        File {
            volume: &mut state.volume,
            ino: self.ino,
        }
        .read_at(offset, output)
    }

    /// Select EOF and commit under one mount lock across independent opens.
    pub fn append(&mut self, input: &[u8], limit: usize, time: u32) -> Result<usize> {
        let mut state = self.mount.state.lock();
        state.check_mounted()?;
        state.publish_create()?;
        let mut file = File { volume: &mut state.volume, ino: self.ino };
        let start = file.size()?;
        let end = start.checked_add(input.len()).filter(|n| *n <= limit).ok_or(Error::TooLarge)?;
        file.write_at(start, input, time)?;
        Ok(end)
    }

    pub fn write_at(&mut self, offset: usize, input: &[u8], unix_time_secs: u32) -> Result<()> {
        let mut state = self.mount.state.lock();
        state.check_mounted()?;
        if input.is_empty() {
            return state.volume.writable();
        }
        if let Some(pending) = &state.pending
            && pending.ino == self.ino
        {
            // Keep the reservation if extending the edit fails before disk I/O.
            let mut edit = pending.edit.clone().resume(&mut state.volume)?;
            edit_file_write(&mut edit, self.ino, offset, input, unix_time_secs)?;
            let status = edit.commit(unix_time_secs);
            return state.finish_create(status);
        }
        state.publish_create()?;
        File {
            volume: &mut state.volume,
            ino: self.ino,
        }
        .write_at(offset, input, unix_time_secs)
    }
}

impl Drop for SharedFile<'_> {
    fn drop(&mut self) {
        let mut state = self.mount.state.lock();
        let mut count = match state.open_files.entry(self.ino) {
            alloc::collections::btree_map::Entry::Occupied(count) => count,
            alloc::collections::btree_map::Entry::Vacant(_) => unreachable!("registered file"),
        };
        if *count.get() == 1 {
            count.remove();
        } else {
            *count.get_mut() -= 1;
        }
    }
}
