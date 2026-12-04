// SPDX-License-Identifier: MPL-2.0

#![no_std]
#![no_main]
#![deny(unsafe_code)]

use aster_libos::{AppExitCode, console};

const FILE_PATH: &str = "assets/message.txt";
const OFFSET: usize = 5;
const EXPECTED: &[u8] = b"assembled from public APIs";

#[ostd::main]
fn main() {
    aster_libos::boot(check_payload);
}

#[cfg(not(feature = "archive-tree"))]
fn check_payload() -> AppExitCode {
    use aster_libos::files::{ReadOnlyFiles, StaticFiles};

    let entries = [(FILE_PATH, b"test:assembled from public APIs".as_slice())];
    let files = StaticFiles::new(&entries);
    let bytes = files.lookup(FILE_PATH).ok().flatten();
    check(bytes.and_then(|bytes| bytes.get(OFFSET..)))
}

#[cfg(feature = "archive-tree")]
fn check_payload() -> AppExitCode {
    use aster_libos::files::{ArchiveTree, BootFiles, FileError};

    let archive = match BootFiles::open() {
        Ok(archive) => archive,
        Err(FileError::MissingArchive) => {
            let _ = console::write(b"External LibOS assembly missing archive\r\n");
            return AppExitCode::Failure;
        }
        Err(_) => return AppExitCode::Failure,
    };
    let Ok(index) = archive.index() else {
        return AppExitCode::Failure;
    };
    let Ok(tree) = ArchiveTree::new(index, 64) else {
        return AppExitCode::Failure;
    };
    check(
        tree.open(FILE_PATH)
            .ok()
            .flatten()
            .map(|file| file.read_at(OFFSET)),
    )
}

fn check(bytes: Option<&[u8]>) -> AppExitCode {
    if bytes != Some(EXPECTED) {
        return AppExitCode::Failure;
    }
    match console::write(b"External LibOS assembly verified\r\n") {
        Ok(()) => AppExitCode::Success,
        Err(_) => AppExitCode::Failure,
    }
}
