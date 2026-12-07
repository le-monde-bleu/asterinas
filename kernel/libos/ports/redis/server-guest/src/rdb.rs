// SPDX-License-Identifier: MPL-2.0

//! Provides Redis startup recovery from one read-only snapshot. The default
//! build exposes neither the preopened directory nor the snapshot descriptor.

#[cfg(feature = "rdb")]
use aster_libos::files::writable::{File, FileSystem};
use wasmi::Error;

const DIRECTORY_FD: i32 = 3;
const SNAPSHOT_FD: i32 = 256;
const SNAPSHOT_PATH: &str = "/dump.rdb";
const BADF: i32 = 8;
#[cfg(feature = "rdb")]
const IO: i32 = 29;
const NOENT: i32 = 44;
#[cfg(feature = "rdb")]
const MFILE: i32 = 33;

#[cfg(feature = "rdb")]
pub type Volume = aster_libos::files::writable::Ext2;
#[cfg(not(feature = "rdb"))]
pub type Volume = ();

pub fn mount() -> Result<Volume, Error> {
    #[cfg(feature = "rdb")]
    {
        use aster_libos::{block, ext2};

        let device = block::lookup_by_name("vda")
            .ok_or_else(|| Error::new("Redis RDB requires an ext2 disk (vda)"))?;
        let volume = ext2::Ext2::mount(device, ext2::Access::ReadOnly)
            .map_err(|error| Error::new(alloc::format!("Redis RDB mount failed: {error:?}")))?;
        // A read-only mount never requests timestamps for filesystem mutations.
        Ok(Volume::new(volume, || 0))
    }
    #[cfg(not(feature = "rdb"))]
    Ok(())
}

pub struct Files<'a> {
    #[cfg(feature = "rdb")]
    volume: &'a Volume,
    #[cfg(not(feature = "rdb"))]
    _volume: &'a Volume,
    #[cfg(feature = "rdb")]
    snapshot: Option<aster_libos::files::writable::Ext2File<'a>>,
    #[cfg(feature = "rdb")]
    offset: usize,
    rights: u64,
}

impl<'a> Files<'a> {
    pub fn new(volume: &'a Volume) -> Self {
        Self {
            #[cfg(feature = "rdb")]
            volume,
            #[cfg(not(feature = "rdb"))]
            _volume: volume,
            #[cfg(feature = "rdb")]
            snapshot: None,
            #[cfg(feature = "rdb")]
            offset: 0,
            rights: 0,
        }
    }

    pub fn directory(&self, fd: i32) -> bool {
        cfg!(feature = "rdb") && fd == DIRECTORY_FD
    }

    pub fn is_open(&self, fd: i32) -> bool {
        #[cfg(feature = "rdb")]
        if fd == SNAPSHOT_FD {
            return self.snapshot.is_some();
        }
        let _ = fd;
        false
    }

    pub fn rights(&self) -> u64 {
        self.rights
    }

    pub fn open(&mut self, fd: i32, path: &[u8], rights: u64) -> Result<i32, i32> {
        if !self.directory(fd) {
            return Err(BADF);
        }
        if Some(path) != SNAPSHOT_PATH.as_bytes().strip_prefix(b"/") {
            return Err(NOENT);
        }
        #[cfg(feature = "rdb")]
        {
            if self.snapshot.is_some() {
                return Err(MFILE);
            }
            match self.volume.open(SNAPSHOT_PATH) {
                Ok(snapshot) => self.snapshot = Some(snapshot),
                Err(aster_libos::files::writable::Error::NotFound) => return Err(NOENT),
                Err(_) => return Err(IO),
            }
            self.offset = 0;
            self.rights = rights;
            Ok(SNAPSHOT_FD)
        }
        #[cfg(not(feature = "rdb"))]
        {
            let _ = rights;
            Err(BADF)
        }
    }

    pub fn close(&mut self, fd: i32) -> bool {
        #[cfg(feature = "rdb")]
        if fd == SNAPSHOT_FD {
            return self.snapshot.take().is_some();
        }
        let _ = fd;
        false
    }

    pub fn read(&mut self, output: &mut [u8]) -> Result<usize, i32> {
        #[cfg(feature = "rdb")]
        if let Some(snapshot) = &mut self.snapshot {
            let count = snapshot.read_at(self.offset, output).map_err(|_| IO)?;
            self.offset += count;
            return Ok(count);
        }
        let _ = output;
        Err(BADF)
    }

    pub fn size(&mut self) -> Result<u64, i32> {
        #[cfg(feature = "rdb")]
        if let Some(snapshot) = &mut self.snapshot {
            return snapshot.size().map(|size| size as u64).map_err(|_| IO);
        }
        Err(BADF)
    }
}
