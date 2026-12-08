// SPDX-License-Identifier: MPL-2.0

use alloc::collections::BTreeMap;

use ostd::sync::Mutex;

use super::{Ext2, File, Result};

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
}

impl SharedExt2 {
    pub fn new(volume: Ext2) -> Self {
        Self {
            state: Mutex::new(State {
                volume,
                open_files: BTreeMap::new(),
            }),
        }
    }

    pub fn open(&self, path: &str) -> Result<SharedFile<'_>> {
        let mut state = self.state.lock();
        let ino = state.volume.lookup_regular_file(path)?;
        Ok(self.register(&mut state, ino))
    }

    pub fn create(&self, path: &str, unix_time_secs: u32) -> Result<SharedFile<'_>> {
        let mut state = self.state.lock();
        let ino = state.volume.create_regular_file(path, unix_time_secs)?;
        Ok(self.register(&mut state, ino))
    }

    pub fn remove_file(&self, path: &str, unix_time_secs: u32) -> Result<()> {
        let mut state = self.state.lock();
        let State { volume, open_files } = &mut *state;
        volume.remove_regular_file(path, unix_time_secs, |ino| open_files.contains_key(&ino))
    }

    /// Renames a regular file within its directory, replacing a closed
    /// regular file if the destination exists. Source handles pin the inode.
    pub fn rename_file(&self, source: &str, destination: &str, unix_time_secs: u32) -> Result<()> {
        let mut state = self.state.lock();
        let State { volume, open_files } = &mut *state;
        volume.rename_regular_file(source, destination, unix_time_secs, |ino| {
            open_files.contains_key(&ino)
        })
    }

    pub fn sync(&self) -> Result<()> {
        self.state.lock().volume.sync()
    }

    /// Releases the mount after its borrowed file handles have been dropped.
    pub fn unmount(self) -> Result<()> {
        self.state.lock().volume.finish_unmount()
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

impl SharedFile<'_> {
    pub fn size(&mut self) -> Result<usize> {
        let mut state = self.mount.state.lock();
        File {
            volume: &mut state.volume,
            ino: self.ino,
        }
        .size()
    }

    pub fn sync(&self) -> Result<()> {
        self.mount.sync()
    }

    pub fn set_len(&mut self, size: usize, unix_time_secs: u32) -> Result<()> {
        let mut state = self.mount.state.lock();
        File {
            volume: &mut state.volume,
            ino: self.ino,
        }
        .set_len(size, unix_time_secs)
    }

    pub fn read_at(&mut self, offset: usize, output: &mut [u8]) -> Result<usize> {
        let mut state = self.mount.state.lock();
        File {
            volume: &mut state.volume,
            ino: self.ino,
        }
        .read_at(offset, output)
    }

    pub fn write_at(&mut self, offset: usize, input: &[u8], unix_time_secs: u32) -> Result<()> {
        let mut state = self.mount.state.lock();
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
