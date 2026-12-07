// SPDX-License-Identifier: MPL-2.0

//! Adapts the files used by Redis foreground RDB recovery and manual saves.

#[cfg(feature = "rdb")]
use aster_libos::files::writable::{File, FileSystem};
use wasmi::Error;

const DIRECTORY_FD: i32 = 3;
const OPEN_FD: i32 = 256;
const SNAPSHOT_PATH: &str = "/dump.rdb";
const BADF: i32 = 8;
#[cfg(feature = "rdb")]
const IO: i32 = 29;
const NOENT: i32 = 44;
pub const CREATE: u32 = 1;
pub const OPEN_DIRECTORY: u32 = 2;
pub const TRUNCATE: u32 = 8;
#[cfg(feature = "rdb")]
const NOSPC: i32 = 51;
#[cfg(feature = "rdb")]
const MFILE: i32 = 33;

#[cfg(feature = "rdb")]
pub type Volume = aster_libos::files::writable::Ext2;
#[cfg(not(feature = "rdb"))]
pub type Volume = ();

pub fn mount(unix_time_secs: fn() -> u32) -> Result<Volume, Error> {
    #[cfg(feature = "rdb")]
    {
        use aster_libos::{block, ext2};

        let device = block::lookup_by_name("vda")
            .ok_or_else(|| Error::new("Redis RDB requires an ext2 disk (vda)"))?;
        let access = if cfg!(feature = "rdb-save") {
            ext2::Access::ReadWrite
        } else {
            ext2::Access::ReadOnly
        };
        let volume = ext2::Ext2::mount(device, access)
            .map_err(|error| Error::new(alloc::format!("Redis RDB mount failed: {error:?}")))?;
        Ok(Volume::new(volume, unix_time_secs))
    }
    #[cfg(not(feature = "rdb"))]
    {
        let _ = unix_time_secs;
        Ok(())
    }
}

#[cfg(feature = "rdb")]
enum Open<'a> {
    Directory,
    File(aster_libos::files::writable::Ext2File<'a>),
}

#[cfg(feature = "rdb")]
fn temporary_path(path: &[u8]) -> Result<alloc::string::String, i32> {
    let pid = path
        .strip_prefix(b"temp-")
        .and_then(|name| name.strip_suffix(b".rdb"));
    if !pid
        .is_some_and(|pid| !pid.is_empty() && pid.len() <= 10 && pid.iter().all(u8::is_ascii_digit))
    {
        return Err(NOENT);
    }
    let name = core::str::from_utf8(path).map_err(|_| NOENT)?;
    Ok(alloc::format!("/{name}"))
}

#[cfg(feature = "rdb")]
fn errno(error: aster_libos::files::writable::Error) -> i32 {
    use aster_libos::{ext2, files::writable::Error};
    match error {
        Error::NotFound => NOENT,
        Error::Ext2(ext2::Error::AlreadyExists) => 20,
        Error::Ext2(ext2::Error::NoSpace) => NOSPC,
        _ => IO,
    }
}

pub struct Files<'a> {
    #[cfg(feature = "rdb")]
    volume: &'a Volume,
    #[cfg(not(feature = "rdb"))]
    _volume: &'a Volume,
    #[cfg(feature = "rdb")]
    opened: Option<Open<'a>>,
    #[cfg(feature = "rdb")]
    offset: usize,
    #[cfg(feature = "rdb")]
    temporary: Option<alloc::string::String>,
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
            opened: None,
            #[cfg(feature = "rdb")]
            offset: 0,
            #[cfg(feature = "rdb")]
            temporary: None,
            rights: 0,
        }
    }

    pub fn is_preopen(&self, fd: i32) -> bool {
        cfg!(feature = "rdb") && fd == DIRECTORY_FD
    }

    pub fn is_open(&self, fd: i32) -> bool {
        #[cfg(feature = "rdb")]
        if fd == OPEN_FD {
            return self.opened.is_some();
        }
        let _ = fd;
        false
    }

    pub fn rights(&self) -> u64 {
        self.rights
    }

    pub fn is_opened_directory(&self, fd: i32) -> bool {
        #[cfg(feature = "rdb")]
        if fd == OPEN_FD {
            return matches!(self.opened, Some(Open::Directory));
        }
        let _ = fd;
        false
    }

    pub fn open(&mut self, fd: i32, path: &[u8], flags: u32, rights: u64) -> Result<i32, i32> {
        if !self.is_preopen(fd) {
            return Err(BADF);
        }
        #[cfg(feature = "rdb")]
        {
            if self.opened.is_some() {
                return Err(MFILE);
            }
            let opened = if flags == 0 && Some(path) == SNAPSHOT_PATH.as_bytes().strip_prefix(b"/")
            {
                Open::File(self.volume.open(SNAPSHOT_PATH).map_err(errno)?)
            } else if cfg!(feature = "rdb-save")
                && matches!(path, b"." | b"")
                && flags & !OPEN_DIRECTORY == 0
            {
                Open::Directory
            } else if cfg!(feature = "rdb-save") && flags == CREATE | TRUNCATE {
                let path = temporary_path(path)?;
                if self.temporary.is_some() {
                    return Err(MFILE);
                }
                let file = match self.volume.create(&path) {
                    Err(aster_libos::files::writable::Error::Ext2(
                        aster_libos::ext2::Error::AlreadyExists,
                    )) => {
                        // A previous guest may have stopped before publishing the snapshot.
                        // Removing a multiply linked file is rejected by the ext2 backend.
                        self.volume.remove(&path).map_err(errno)?;
                        self.volume.create(&path).map_err(errno)?
                    }
                    result => result.map_err(errno)?,
                };
                self.temporary = Some(path);
                Open::File(file)
            } else {
                return Err(NOENT);
            };
            self.opened = Some(opened);
            self.offset = 0;
            self.rights = rights;
            Ok(OPEN_FD)
        }
        #[cfg(not(feature = "rdb"))]
        {
            let _ = (path, flags, rights);
            Err(BADF)
        }
    }

    pub fn close(&mut self, fd: i32) -> bool {
        #[cfg(feature = "rdb")]
        if fd == OPEN_FD {
            return self.opened.take().is_some();
        }
        let _ = fd;
        false
    }

    pub fn read(&mut self, output: &mut [u8]) -> Result<usize, i32> {
        #[cfg(feature = "rdb")]
        if let Some(Open::File(snapshot)) = &mut self.opened {
            let count = snapshot.read_at(self.offset, output).map_err(errno)?;
            self.offset += count;
            return Ok(count);
        }
        let _ = output;
        Err(BADF)
    }

    pub fn write(&mut self, input: &[u8]) -> Result<usize, i32> {
        #[cfg(feature = "rdb")]
        if let Some(Open::File(file)) = &mut self.opened {
            // The ext2 edit stages every affected block in kernel memory.
            let input = &input[..input.len().min(64 * 1024)];
            file.write_at(self.offset, input).map_err(errno)?;
            self.offset += input.len();
            return Ok(input.len());
        }
        let _ = input;
        Err(BADF)
    }

    pub fn sync(&self) -> Result<(), i32> {
        #[cfg(feature = "rdb")]
        match &self.opened {
            Some(Open::Directory) => return self.volume.sync().map_err(errno),
            Some(Open::File(file)) => return file.sync().map_err(errno),
            None => {}
        }
        Err(BADF)
    }

    pub fn rename(&mut self, from: (i32, &[u8]), to: (i32, &[u8])) -> Result<(), i32> {
        if !cfg!(feature = "rdb-save") || !self.is_preopen(from.0) || !self.is_preopen(to.0) {
            return Err(BADF);
        }
        if Some(to.1) != SNAPSHOT_PATH.as_bytes().strip_prefix(b"/") {
            return Err(NOENT);
        }
        #[cfg(feature = "rdb")]
        {
            let path = self.owned_temporary(from.1)?;
            self.volume
                .rename_file(path, SNAPSHOT_PATH)
                .map_err(errno)?;
            self.temporary = None;
            Ok(())
        }
        #[cfg(not(feature = "rdb"))]
        Err(BADF)
    }

    pub fn unlink(&mut self, fd: i32, path: &[u8]) -> Result<(), i32> {
        if !cfg!(feature = "rdb-save") || !self.is_preopen(fd) {
            return Err(BADF);
        }
        #[cfg(feature = "rdb")]
        {
            self.volume
                .remove(self.owned_temporary(path)?)
                .map_err(errno)?;
            self.temporary = None;
            Ok(())
        }
        #[cfg(not(feature = "rdb"))]
        {
            let _ = path;
            Err(BADF)
        }
    }

    #[cfg(feature = "rdb")]
    fn owned_temporary(&self, path: &[u8]) -> Result<&str, i32> {
        let owned = self.temporary.as_deref().ok_or(NOENT)?;
        if owned.as_bytes().strip_prefix(b"/") != Some(path) {
            return Err(NOENT);
        }
        Ok(owned)
    }

    pub fn size(&mut self) -> Result<u64, i32> {
        #[cfg(feature = "rdb")]
        if let Some(Open::File(snapshot)) = &mut self.opened {
            return snapshot.size().map(|size| size as u64).map_err(errno);
        }
        Err(BADF)
    }
}
