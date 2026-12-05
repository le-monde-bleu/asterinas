// SPDX-License-Identifier: MPL-2.0

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use aster_libos::{AppExitCode, console};

const PATH: &str = "/lost+found/fixture";
const TEMP: &str = "/lost+found/temporary";

#[ostd::main]
fn main() {
    aster_libos::boot(check);
}

fn check() -> AppExitCode {
    #[cfg(feature = "ramfs")]
    {
        use aster_libos::files::ramfs::{Error, RamFs};

        let mut fs = RamFs::new();
        assert!(matches!(fs.create(PATH), Err(Error::NotFound)));
        fs.create_dir("/lost+found").unwrap();
        assert!(matches!(fs.open(PATH), Err(Error::NotFound)));
        exercise(
            &mut fs,
            |fs| {
                let mut file = fs.create(PATH).unwrap();
                file.write_at(0, b"hi").unwrap();
            },
            |fs, offset, output| fs.open(PATH).unwrap().read_at(offset, output),
        );
        assert!(matches!(fs.create(PATH), Err(Error::AlreadyExists)));
        assert!(matches!(fs.open("/lost+found"), Err(Error::NotFile)));
        assert!(matches!(
            fs.open("/lost+found//fixture"),
            Err(Error::InvalidPath)
        ));
        let mut file = fs.open(PATH).unwrap();
        assert_eq!(file.write_at(usize::MAX, b"x"), Err(Error::TooLarge));
        file.write_at(4, b"!").unwrap();
        let mut data = [0xff; 5];
        assert_eq!(file.read_at(0, &mut data), 5);
        assert_eq!(&data, b"hi\0\0!");
        assert_eq!(fs.remove_file("/lost+found"), Err(Error::NotFile));
        assert_eq!(fs.remove_file("relative"), Err(Error::InvalidPath));
        exercise_removal(
            &mut fs,
            |fs| {
                let mut file = fs.create(TEMP).unwrap();
                assert_empty(|buf| file.read_at(0, buf));
                file.write_at(4096, b"x").unwrap();
            },
            |fs| fs.remove_file(TEMP).unwrap(),
            |fs| {
                assert!(matches!(fs.open(TEMP), Err(Error::NotFound)));
                assert_eq!(fs.remove_file(TEMP), Err(Error::NotFound));
            },
        );
        console::write(b"files fixture: volatile boot, EOF and removal passed\r\n").unwrap();
    }
    #[cfg(feature = "ext2")]
    {
        use aster_libos::{
            block,
            ext2::{Access, Error, Ext2},
        };

        const TIME: u32 = 1_700_000_000;
        let device = block::lookup_by_name("vda").unwrap();
        {
            let mut ro = Ext2::mount(device.clone(), Access::ReadOnly).unwrap();
            assert_eq!(ro.remove_file(TEMP, TIME), Err(Error::ReadOnly));
        }
        let mut fs = match Ext2::mount(device, Access::ReadWrite) {
            Ok(fs) => fs,
            Err(Error::InvalidVolume) => {
                console::write(b"files fixture: inconsistent links rejected\r\n").unwrap();
                return AppExitCode::Success;
            }
            Err(error) => panic!("unexpected mount failure: {error:?}"),
        };
        assert_eq!(fs.remove_file("relative", TIME), Err(Error::InvalidPath));
        assert_eq!(fs.remove_file("/lost+found", TIME), Err(Error::NotFile));
        assert_eq!(
            fs.remove_file("/hardlink-original", TIME),
            Err(Error::Unsupported)
        );
        assert!(fs.open("/hardlink-original").is_ok());
        assert!(fs.open("/hardlink-alias").is_ok());
        assert!(matches!(fs.open(TEMP), Err(Error::NotFound)));
        let fresh = match fs.open(PATH) {
            Ok(_) => false,
            Err(Error::NotFound) => true,
            Err(error) => panic!("unexpected open failure: {error:?}"),
        };
        exercise(
            &mut fs,
            |fs| {
                if fresh {
                    fs.create(PATH, TIME)
                        .unwrap()
                        .write_at(0, b"hi", TIME)
                        .unwrap();
                    fs.sync().unwrap();
                }
            },
            |fs, offset, output| fs.open(PATH).unwrap().read_at(offset, output).unwrap(),
        );
        let marker: &[u8] = if fresh {
            exercise_removal(
                &mut fs,
                |fs| {
                    let mut file = fs.create(TEMP, TIME).unwrap();
                    assert_empty(|buf| file.read_at(0, buf).unwrap());
                    file.write_at(4096, b"x", TIME).unwrap();
                    file.write_at(13 * 4096, b"y", TIME).unwrap();
                },
                |fs| fs.remove_file(TEMP, TIME).unwrap(),
                |fs| {
                    assert!(matches!(fs.open(TEMP), Err(Error::NotFound)));
                    assert_eq!(fs.remove_file(TEMP, TIME), Err(Error::NotFound));
                },
            );
            check_directory_reuse(&mut fs, TIME);
            b"files fixture: persistent write, EOF and removal passed\r\n"
        } else {
            b"files fixture: persistent reboot, EOF and removal passed\r\n"
        };
        console::write(marker).unwrap();
    }
    AppExitCode::Success
}

fn exercise<F>(
    fs: &mut F,
    prepare: impl FnOnce(&mut F),
    read: impl Fn(&mut F, usize, &mut [u8]) -> usize,
) {
    prepare(fs);
    let mut buf = [b'x'; 64];
    let mut expected = buf;
    expected[0] = b'i';
    assert_eq!(read(fs, 1, &mut buf), 1);
    assert_eq!(buf, expected);
    assert_eq!(read(fs, 2, &mut buf), 0);
    assert_eq!(buf, expected);
    assert_eq!(read(fs, 0, &mut buf[..2]), 2);
    assert_eq!(&buf[..2], b"hi");
}

fn assert_empty(read: impl FnOnce(&mut [u8]) -> usize) {
    let mut buf = [b'x'; 8];
    assert_eq!(read(&mut buf), 0);
    assert_eq!(buf, [b'x'; 8]);
}

fn exercise_removal<F>(
    fs: &mut F,
    create_and_write: impl Fn(&mut F),
    remove: impl Fn(&mut F),
    assert_missing: impl Fn(&mut F),
) {
    assert_missing(fs);
    for _ in 0..8 {
        create_and_write(fs);
        remove(fs);
        assert_missing(fs);
    }
}

#[cfg(feature = "ext2")]
fn check_directory_reuse(fs: &mut aster_libos::ext2::Ext2, time: u32) {
    const PREFIX: &[u8] = b"/reuse/";
    let mut path = [b'x'; 7 + 255];
    path[..PREFIX.len()].copy_from_slice(PREFIX);

    let prefix_len = PREFIX.len();
    for ch in b'a'..=b'b' {
        path[prefix_len] = ch;
        fs.remove_file(
            core::str::from_utf8(&path[..prefix_len + 64]).unwrap(),
            time,
        )
        .unwrap();
    }
    // The name fits only in the combined space of the two deleted records.
    fs.create(
        core::str::from_utf8(&path[..prefix_len + 100]).unwrap(),
        time,
    )
    .unwrap();
    fs.remove_file(
        core::str::from_utf8(&path[..prefix_len + 100]).unwrap(),
        time,
    )
    .unwrap();
}
