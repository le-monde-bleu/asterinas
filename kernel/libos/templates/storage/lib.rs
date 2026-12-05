// SPDX-License-Identifier: MPL-2.0

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use aster_libos::{
    AppExitCode, console,
    files::writable::{Error, File, FileSystem, Result},
};

const PATH: &str = "/message";
const SCRATCH: &str = "/scratch";
const MESSAGE: &[u8] = b"Hello from the external LibOS application";

#[cfg(any(
    all(feature = "ramfs", feature = "ext2"),
    not(any(feature = "ramfs", feature = "ext2"))
))]
compile_error!("select one storage profile, ramfs or ext2");

#[ostd::main]
fn main() {
    aster_libos::boot(|| {
        let result = run().and_then(|marker| console::write(marker).map_err(|_| Error::Io));
        match result {
            Ok(()) => AppExitCode::Success,
            Err(error) => {
                ostd::early_println!("storage application failed: {:?}", error);
                AppExitCode::Failure
            }
        }
    });
}

#[cfg(feature = "ramfs")]
fn run() -> Result<&'static [u8]> {
    let fs = aster_libos::files::ramfs::SharedRamFs::new();
    assert!(!exercise(&fs)?);
    Ok(b"storage application: volatile file verified\r\n")
}

#[cfg(feature = "ext2")]
fn run() -> Result<&'static [u8]> {
    use aster_libos::{
        block,
        ext2::{Access, Ext2},
        files::writable,
    };

    let disk = block::lookup_by_name("vda").ok_or(Error::NotFound)?;
    let mounted = Ext2::mount(disk, Access::ReadWrite)?;
    // A fixed time makes this demonstration's disk changes reproducible.
    let fs = writable::Ext2::new(mounted, || 1_700_000_000);
    let existing = exercise(&fs)?;
    fs.sync()?;
    Ok(if existing {
        b"storage application: persistent file read back\r\n"
    } else {
        b"storage application: persistent file written\r\n"
    })
}

fn exercise(fs: &impl FileSystem) -> Result<bool> {
    let (mut main, existing) = match fs.open(PATH) {
        Ok(file) => (file, true),
        Err(Error::NotFound) => (fs.create(PATH)?, false),
        Err(error) => return Err(error),
    };
    let mut scratch = fs.create(SCRATCH)?;
    let mut reopened = fs.open(SCRATCH)?;
    write_contents(&mut scratch)?;
    exercise_resize(&mut scratch, &mut reopened)?;
    if !existing {
        write_contents(&mut main)?;
    }
    assert_eq!(fs.remove(SCRATCH), Err(Error::Busy));
    drop(scratch);
    assert_eq!(fs.remove(SCRATCH), Err(Error::Busy));
    drop(reopened);
    fs.remove(SCRATCH)?;
    assert!(matches!(fs.open(SCRATCH), Err(Error::NotFound)));
    check_contents(&mut main)?;
    let mut replacement = fs.create(SCRATCH)?;
    assert_eq!(replacement.read_at(0, &mut [0])?, 0);
    drop(replacement);
    fs.remove(SCRATCH)?;
    Ok(existing)
}

fn exercise_resize(file: &mut impl File, other: &mut impl File) -> Result<()> {
    const BLOCK: usize = 4096;
    const INDIRECT: usize = 12 * BLOCK;
    file.write_at(INDIRECT + 3, b"abc")?;
    file.write_at(INDIRECT + BLOCK + 3, b"def")?;
    file.set_len(INDIRECT + 4)?;
    assert_eq!(other.size()?, INDIRECT + 4);
    let mut read = [0xff; 3];
    assert_eq!(other.read_at(INDIRECT + 3, &mut read)?, 1);
    assert_eq!(read, [b'a', 0xff, 0xff]);
    assert_eq!(other.read_at(INDIRECT + 4, &mut read)?, 0);
    file.set_len(INDIRECT + BLOCK + 6)?;
    assert_eq!(other.read_at(INDIRECT + 3, &mut read)?, 3);
    assert_eq!(read, [b'a', 0, 0]);
    assert_eq!(other.read_at(INDIRECT + BLOCK + 3, &mut read)?, 3);
    assert_eq!(read, [0; 3]);
    file.set_len(5)?;
    file.set_len(INDIRECT + BLOCK + 6)?;
    assert_eq!(other.read_at(INDIRECT + 3, &mut read)?, 3);
    assert_eq!(read, [0; 3]);
    assert_eq!(other.read_at(5, &mut read)?, 3);
    assert_eq!(read, [0; 3]);
    Ok(())
}

fn write_contents(file: &mut impl File) -> Result<()> {
    let (prefix, suffix) = MESSAGE.split_at(5);
    file.write_at(0, prefix)?;
    file.write_at(prefix.len(), suffix)?;
    check_contents(file)
}

fn check_contents(file: &mut impl File) -> Result<()> {
    let mut data = [0; MESSAGE.len() + 1];
    assert_eq!(file.read_at(0, &mut data)?, MESSAGE.len());
    assert_eq!(&data[..MESSAGE.len()], MESSAGE);
    assert_eq!(data[MESSAGE.len()], 0);
    assert_eq!(file.read_at(MESSAGE.len(), &mut data)?, 0);
    Ok(())
}
