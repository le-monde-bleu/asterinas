// SPDX-License-Identifier: MPL-2.0

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use aster_libos::{AppExitCode, console};

const PATH: &str = "/message";
const MESSAGE: &[u8] = b"Hello from the external LibOS application";

#[cfg(any(
    all(feature = "ramfs", feature = "ext2"),
    not(any(feature = "ramfs", feature = "ext2"))
))]
compile_error!("select one storage profile, ramfs or ext2");

#[ostd::main]
fn main() {
    aster_libos::boot(run);
}

#[cfg(feature = "ramfs")]
fn run() -> AppExitCode {
    use aster_libos::files::ramfs::RamFs;

    let mut fs = RamFs::new();
    if fs.open(PATH).is_ok() {
        return AppExitCode::Failure;
    }
    let Ok(mut file) = fs.create(PATH) else {
        return AppExitCode::Failure;
    };
    let mut actual = [0; MESSAGE.len()];
    if file.write_at(0, MESSAGE).is_err() || file.read_at(0, &mut actual) != actual.len() {
        return AppExitCode::Failure;
    }
    verify(actual, b"storage application: volatile file verified\r\n")
}

#[cfg(feature = "ext2")]
fn run() -> AppExitCode {
    use aster_libos::{
        block,
        ext2::{Access, Error, Ext2, Result},
    };

    fn exercise() -> Result<AppExitCode> {
        // A fixed time makes this demonstration's disk changes reproducible.
        const TIME: u32 = 1_700_000_000;
        let disk = block::lookup_by_name("vda").ok_or(Error::NotFound)?;
        let mut fs = Ext2::mount(disk, Access::ReadWrite)?;
        let mut actual = [0; MESSAGE.len()];
        let marker = match fs.open(PATH) {
            Ok(mut file) => {
                if file.read_at(0, &mut actual)? != actual.len()
                    || file.read_at(MESSAGE.len(), &mut [0])? != 0
                {
                    return Ok(AppExitCode::Failure);
                }
                b"storage application: persistent file read back\r\n".as_slice()
            }
            Err(Error::NotFound) => {
                let mut file = fs.create(PATH, TIME)?;
                file.write_at(0, MESSAGE, TIME)?;
                if file.read_at(0, &mut actual)? != actual.len() {
                    return Ok(AppExitCode::Failure);
                }
                b"storage application: persistent file written\r\n".as_slice()
            }
            Err(error) => return Err(error),
        };
        Ok(verify(actual, marker))
    }

    exercise().unwrap_or_else(|error| {
        ostd::early_println!("storage application failed: {:?}", error);
        AppExitCode::Failure
    })
}

fn verify(actual: [u8; MESSAGE.len()], marker: &[u8]) -> AppExitCode {
    if actual.as_slice() == MESSAGE && console::write(marker).is_ok() {
        AppExitCode::Success
    } else {
        AppExitCode::Failure
    }
}
