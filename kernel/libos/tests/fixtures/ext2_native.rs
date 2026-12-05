// SPDX-License-Identifier: MPL-2.0

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use aster_libos::{AppExitCode, console};

#[ostd::main]
fn main() {
    aster_libos::boot(check);
}

#[cfg(not(feature = "ext2"))]
fn check() -> AppExitCode {
    use aster_libos::files::{ReadOnlyFiles, StaticFiles};

    let entries: &[(&str, &[u8])] = &[("boot.txt", b"embedded")];
    assert_eq!(
        StaticFiles::new(entries).lookup("boot.txt").unwrap(),
        Some(entries[0].1)
    );
    console::write(b"ext2 fixture: omitted\r\n").unwrap();
    AppExitCode::Success
}

#[cfg(feature = "ext2")]
fn check() -> AppExitCode {
    match exercise() {
        Ok(message) => {
            console::write(message).unwrap();
            AppExitCode::Success
        }
        Err(e) => {
            ostd::early_println!("ext2 fixture failed: {:?}", e);
            AppExitCode::Failure
        }
    }
}

#[cfg(feature = "ext2")]
fn exercise() -> aster_libos::ext2::Result<&'static [u8]> {
    use aster_libos::{
        block,
        ext2::{Access, Error, Ext2},
    };

    // Includes the NUL that is part of sizeof(payload) in the Linux fixture.
    const PAYLOAD: &[u8] = b"Asterinas ext2 writeback regression\n\0";
    const TIME: u32 = 1_700_000_000;
    let dev = block::lookup_by_name("vda").ok_or(Error::NotFound)?;
    let mut fs = Ext2::mount(dev.clone(), Access::ReadWrite)?;
    assert!(matches!(
        Ext2::mount(dev.clone(), Access::ReadOnly),
        Err(Error::Busy)
    ));
    let created = match fs.open("/payload") {
        Ok(_) => false,
        Err(Error::NotFound) => true,
        Err(e) => return Err(e),
    };
    if created {
        let mut file = match fs.create("/payload", TIME) {
            Ok(file) => file,
            Err(Error::Io) => {
                assert!(matches!(fs.open("/payload"), Err(Error::Io)));
                assert_eq!(fs.sync(), Err(Error::Io));
                drop(fs);
                let mut ro = match Ext2::mount(dev, Access::ReadOnly) {
                    Ok(ro) => ro,
                    Err(Error::InvalidVolume) => {
                        return Ok(b"ext2 fixture: interrupted update fenced\r\n");
                    }
                    Err(error) => return Err(error),
                };
                assert!(matches!(ro.open("/payload"), Err(Error::NotFound)));
                return Ok(b"ext2 fixture: device rejected write\r\n");
            }
            Err(e) => return Err(e),
        };
        file.write_at(0, PAYLOAD, TIME)?;
        assert!(matches!(
            fs.create("/payload", TIME),
            Err(Error::AlreadyExists)
        ));
        let mut sparse = fs.create("/lost+found/offsets", TIME)?;
        sparse.write_at(4094, b"abXY", TIME)?;
        sparse.write_at(4096, b"cd", TIME)?;
        sparse.write_at(3 * 4096, b"Z", TIME)?;
        assert_eq!(sparse.write_at(12 * 4096, &[1], TIME), Err(Error::TooLarge));
    }
    let mut actual = [0xff; 96];
    let mut file = fs.open("/payload")?;
    let count = file.read_at(0, &mut actual)?;
    assert_eq!(&actual[..count], PAYLOAD);
    assert_eq!(file.read_at(count, &mut actual)?, 0);
    let mut sparse = fs.open("/lost+found/offsets")?;
    assert_eq!(sparse.read_at(4090, &mut actual[..8])?, 8);
    assert_eq!(&actual[..8], b"\0\0\0\0abcd");
    actual.fill(0xff);
    assert_eq!(sparse.read_at(3 * 4096 - 4, &mut actual)?, 5);
    assert_eq!(&actual[..5], &[0, 0, 0, 0, b'Z']);
    fs.sync()?;
    drop(fs);
    let mut ro = Ext2::mount(dev, Access::ReadOnly)?;
    assert!(matches!(ro.create("/other", TIME), Err(Error::ReadOnly)));
    assert_eq!(
        ro.open("/payload")?.write_at(0, b"x", TIME),
        Err(Error::ReadOnly)
    );
    Ok(if created {
        b"ext2 fixture: created and synced\r\n"
    } else {
        b"ext2 fixture: reboot readback\r\n"
    })
}
