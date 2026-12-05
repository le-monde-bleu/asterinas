// SPDX-License-Identifier: MPL-2.0

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use aster_libos::{AppExitCode, console};

const PATH: &str = "/lost+found/fixture";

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
        console::write(b"files fixture: volatile boot and EOF passed\r\n").unwrap();
    }
    #[cfg(feature = "ext2")]
    {
        use aster_libos::{
            block,
            ext2::{Access, Error, Ext2},
        };

        const TIME: u32 = 1_700_000_000;
        let device = block::lookup_by_name("vda").unwrap();
        let mut fs = Ext2::mount(device, Access::ReadWrite).unwrap();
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
            b"files fixture: persistent write and EOF passed\r\n"
        } else {
            b"files fixture: persistent reboot and EOF passed\r\n"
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
