// SPDX-License-Identifier: MPL-2.0

//! Read-only regular files exported by a VirtIO filesystem device.

use alloc::{sync::Arc, vec::Vec};

use aster_fuse::{
    FuseError, FuseFileHandle, FuseNodeId, LookupOperation, OpenOperation, OpenReq, ReadReq,
    ReleaseFlags, ReleaseKind, ops::release::ReleaseOptions,
};
use aster_virtio::device::filesystem::device::{self, FileSystemDevice, FuseSession};
use ostd::{
    mm::{VmWriter, io::util::HasVmReaderWriter},
    sync::Mutex,
};

const REGULAR_FILE: u32 = 0o100000;
const DIRECTORY: u32 = 0o040000;
const TYPE_MASK: u32 = 0o170000;
// One page fits the peer's limit even when FUSE_INIT negotiates few pages.
const MAX_READ: usize = 4096;
const MAX_NAME_LENGTH: usize = 255;
const FUSE_ENOENT: i32 = -2;
const READ_ONLY: u32 = 0;
static SESSIONS: Mutex<Vec<Arc<SessionSlot>>> = Mutex::new(Vec::new());

struct SessionSlot {
    device: Arc<FileSystemDevice>,
    session: Mutex<Option<Arc<FuseSession>>>,
}

#[derive(Debug)]
pub enum Error {
    DeviceNotFound,
    InvalidPath,
    NotFound,
    NotDirectory,
    NotRegularFile,
    Fuse(FuseError),
}

impl From<FuseError> for Error {
    fn from(error: FuseError) -> Self {
        match error {
            FuseError::RemoteError(FUSE_ENOENT) => Self::NotFound,
            error => Self::Fuse(error),
        }
    }
}

/// A VirtIO filesystem session. Operations and handle destruction can sleep.
pub struct SharedRoot(Arc<FuseSession>);

impl SharedRoot {
    pub fn from_tag(tag: &str) -> Result<Self, Error> {
        let device = device::find_device_by_tag(tag).ok_or(Error::DeviceNotFound)?;
        let slot = {
            let mut sessions = SESSIONS.lock();
            if let Some(slot) = sessions
                .iter()
                .find(|slot| Arc::ptr_eq(&slot.device, &device))
            {
                slot.clone()
            } else {
                let slot = Arc::new(SessionSlot {
                    device,
                    session: Mutex::new(None),
                });
                sessions.push(slot.clone());
                slot
            }
        };
        // FUSE_INIT changes server state, so hold only this device's lock
        // until its single session is available to all callers.
        let mut active = slot.session.lock();
        let session = match active.as_ref() {
            Some(session) => session.clone(),
            None => {
                let session = FuseSession::new(slot.device.clone())?;
                *active = Some(session.clone());
                session
            }
        };
        Ok(Self(session))
    }

    /// Opens a regular file by a canonical path relative to the exported root.
    /// Empty, dot, and dot-dot components are invalid. Symbolic links are
    /// rejected at every component.
    pub fn open(&self, path: &str) -> Result<File<'_>, Error> {
        if path.contains('\0')
            || path
                .split('/')
                .any(|name| matches!(name, "" | "." | "..") || name.len() > MAX_NAME_LENGTH)
        {
            return Err(Error::InvalidPath);
        }
        let mut names = path.split('/').peekable();
        let mut parent: Option<LookupRef<'_>> = None;
        while let Some(name) = names.next() {
            let node = parent
                .as_ref()
                .map_or(aster_fuse::FUSE_ROOT_ID, |parent| parent.node);
            let entry = self.0.do_fuse_op(node, LookupOperation::new(name))?;
            let node = entry.nodeid();
            if node.as_u64() == 0 {
                return Err(Error::NotFound);
            }
            let lookup = LookupRef {
                session: &self.0,
                node,
            };
            let kind = entry.attr().mode() & TYPE_MASK;
            if names.peek().is_some() {
                if kind != DIRECTORY {
                    return Err(Error::NotDirectory);
                }
                parent = Some(lookup);
            } else {
                if kind != REGULAR_FILE {
                    return Err(Error::NotRegularFile);
                }
                let opened = self
                    .0
                    .do_fuse_op(node, OpenOperation::new(OpenReq::new(READ_ONLY)))?;
                return Ok(File {
                    lookup,
                    handle: Some(opened.fh()),
                });
            }
        }
        Err(Error::InvalidPath)
    }
}

struct LookupRef<'a> {
    session: &'a FuseSession,
    node: FuseNodeId,
}

impl Drop for LookupRef<'_> {
    fn drop(&mut self) {
        let _ = self.session.forget(self.node, 1);
    }
}

/// An open regular file in the host export.
pub struct File<'a> {
    // Drop sends RELEASE before the lookup reference sends FORGET.
    lookup: LookupRef<'a>,
    handle: Option<FuseFileHandle>,
}

impl File<'_> {
    /// Reads up to 4 KiB. Advance the offset by the number of bytes returned.
    /// With a nonempty destination, zero means EOF.
    pub fn read_at(&self, offset: u64, output: &mut [u8]) -> Result<usize, Error> {
        let request_len = output.len().min(MAX_READ);
        let output = &mut output[..request_len];
        if output.is_empty() {
            return Ok(0);
        }
        let handle = self
            .handle
            .ok_or(Error::Fuse(FuseError::MalformedResponse))?;
        let session = self.lookup.session;
        let buffer = session.alloc_read_buf(output.len())?;
        let request = ReadReq::new(handle, offset, output.len() as u32, READ_ONLY);
        let count = session.read(self.lookup.node, request, buffer.clone())?;
        let mut reader = buffer.reader().map_err(FuseError::ResourceAlloc)?;
        reader.limit(count);
        if reader.read(&mut VmWriter::from(output)) != count {
            return Err(Error::Fuse(FuseError::MalformedResponse));
        }
        Ok(count)
    }

    /// Releases the host handle and returns any error from the transport or server.
    pub fn close(mut self) -> Result<(), Error> {
        self.release()
    }

    fn release(&mut self) -> Result<(), Error> {
        if let Some(handle) = self.handle.take() {
            let result = self.lookup.session.release(
                self.lookup.node,
                handle,
                READ_ONLY,
                ReleaseOptions::new(ReleaseKind::File, ReleaseFlags::empty()),
            );
            if matches!(result, Err(FuseError::ResourceAlloc(_))) {
                // This request was never submitted. An explicit close still
                // gets one cleanup attempt when the handle is dropped.
                self.handle = Some(handle);
            }
            result?;
        }
        Ok(())
    }
}

impl Drop for File<'_> {
    fn drop(&mut self) {
        let _ = self.release();
    }
}
