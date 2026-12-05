// SPDX-License-Identifier: MPL-2.0

use alloc::{vec, vec::Vec};

use aster_libos::files::writable::{Error, File, FileSystem, Result};
use picoserve::{
    io::Write,
    response::{Content, StatusCode},
};

#[cfg(all(feature = "file-ramfs", feature = "file-ext2"))]
compile_error!("select one HTTP file backend");

#[cfg(feature = "file-ramfs")]
pub(super) type Storage = aster_libos::files::ramfs::SharedRamFs;

#[cfg(not(feature = "file-ramfs"))]
pub(super) type Storage = aster_libos::files::writable::Ext2;

pub(super) fn prepare() -> Result<Storage> {
    #[cfg(feature = "file-ramfs")]
    let fs = Storage::new();
    #[cfg(not(feature = "file-ramfs"))]
    let fs = {
        use aster_libos::{block, ext2};

        let disk = block::lookup_by_name("vda").ok_or(Error::NotFound)?;
        let mount = ext2::Ext2::mount(disk, ext2::Access::ReadWrite)?;
        Storage::new(mount, || 1_700_000_000)
    };
    seed_files(&fs)?;
    Ok(fs)
}

fn seed_files(fs: &impl FileSystem) -> Result<()> {
    for (path, size) in [
        ("/4096bytes.html", 4096),
        ("/32768bytes.html", 32768),
        ("/65536bytes.html", 65536),
        ("/short.html", 5),
    ] {
        match fs.open(path) {
            Ok(_) => {}
            Err(Error::NotFound) => write_fixture(&mut fs.create(path)?, size)?,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn write_fixture(file: &mut impl File, size: usize) -> Result<()> {
    let data: Vec<_> = (0..size).map(|index| b'a' + (index % 26) as u8).collect();
    file.write_at(0, &data)
}

pub(super) fn response(fs: &impl FileSystem, path: &str, limit: usize) -> ResultResponse {
    match read_file(fs, path, limit) {
        Ok(body) => Ok(FileBody(body)),
        Err(Error::NotFound) => Err((StatusCode::NOT_FOUND, "file not found")),
        Err(_) => Err((StatusCode::INTERNAL_SERVER_ERROR, "could not read file")),
    }
}

type ResultResponse = core::result::Result<FileBody, (StatusCode, &'static str)>;

fn read_file(fs: &impl FileSystem, path: &str, limit: usize) -> Result<Vec<u8>> {
    let mut file = fs.open(path)?;
    let mut body = vec![0; limit + 1];
    let mut length = 0;
    while length < body.len() {
        let count = file.read_at(length, &mut body[length..])?;
        if count == 0 {
            body.truncate(length);
            return Ok(body);
        }
        length += count;
    }
    Err(Error::Io)
}

pub(super) struct FileBody(Vec<u8>);

impl Content for FileBody {
    fn content_type(&self) -> &'static str {
        "text/html"
    }

    fn content_length(&self) -> usize {
        self.0.len()
    }

    async fn write_content<W: Write>(self, mut writer: W) -> core::result::Result<(), W::Error> {
        writer.write_all(&self.0).await
    }
}
