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
    let mut fs = aster_libos::files::ramfs::RamFs::new();
    assert!(!exercise(&mut fs)?);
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
    let mut fs = writable::Ext2::new(mounted, || 1_700_000_000);
    let existing = exercise(&mut fs)?;
    fs.sync()?;
    Ok(if existing {
        b"storage application: persistent file read back\r\n"
    } else {
        b"storage application: persistent file written\r\n"
    })
}

fn exercise(fs: &mut impl FileSystem) -> Result<bool> {
    let existing = match fs.open(PATH) {
        Ok(mut file) => {
            check_contents(&mut file)?;
            true
        }
        Err(Error::NotFound) => false,
        Err(error) => return Err(error),
    };
    if !existing {
        write_contents(&mut fs.create(PATH)?)?;
    }

    write_contents(&mut fs.create(SCRATCH)?)?;
    fs.remove(SCRATCH)?;
    assert!(matches!(fs.open(SCRATCH), Err(Error::NotFound)));
    Ok(existing)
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
