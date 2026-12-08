// SPDX-License-Identifier: MPL-2.0

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

#[cfg(feature = "ext2")]
extern crate alloc;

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
    const DIRECT_END: usize = 12 * 4096;
    const SINGLE_END: usize = DIRECT_END + 4096 * 1024;
    const FIRST_DOUBLE_LEAF_END: usize = SINGLE_END + 4096 * 1024;
    const FILE_LIMIT: usize = i32::MAX as usize;
    const LARGE: &str = "/large";
    let expected: alloc::vec::Vec<_> = (0usize..1024 * 1024)
        .map(|offset| (offset ^ (offset >> 12)) as u8)
        .collect();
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
        sparse.write_at(DIRECT_END - 2, b"abcd", TIME)?;
        sparse.write_at(SINGLE_END - 2, b"efgh", TIME)?;
        sparse.write_at(FIRST_DOUBLE_LEAF_END - 2, b"ijkl", TIME)?;
        sparse.write_at(FILE_LIMIT - 1, b"Z", TIME)?;
        assert_eq!(
            sparse.write_at(FILE_LIMIT, b"!", TIME),
            Err(Error::TooLarge)
        );
        let mut large = fs.create(LARGE, TIME)?;
        let mut initial = expected.clone();
        const BATCH_BYTES: usize = 16 * 4096;
        initial[..BATCH_BYTES].fill(0);
        large.write_at(0, &initial, TIME)?;
        {
            let mut discarded = large.begin_overwrite(0..BATCH_BYTES)?;
            discarded.write_at(0, &expected[..4096])?;
        }
        let mut unchanged = [0xff; 4096];
        assert_eq!(large.read_at(0, &mut unchanged)?, unchanged.len());
        assert_eq!(unchanged, [0; 4096]);
        let mut batch = large.begin_overwrite(0..BATCH_BYTES)?;
        assert!(matches!(
            batch.write_at(BATCH_BYTES, &expected[..4096]),
            Err(Error::Unsupported)
        ));
        for (index, block) in expected[..BATCH_BYTES]
            .as_chunks::<4096>()
            .0
            .iter()
            .enumerate()
        {
            batch.write_at(index * 4096, block)?;
        }
        batch.sync(TIME)?;
        #[cfg(feature = "multi-group-fixture")]
        for number in 0..8_u8 {
            let path = alloc::format!("/lost+found/extra-{number}");
            fs.create(&path, TIME)?.write_at(0, &[number], TIME)?;
        }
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
    assert_eq!(sparse.read_at(3 * 4096 - 4, &mut actual)?, actual.len());
    assert_eq!(&actual[..5], &[0, 0, 0, 0, b'Z']);
    assert!(actual[5..].iter().all(|&byte| byte == 0));
    assert_eq!(sparse.read_at(DIRECT_END - 2, &mut actual[..8])?, 8);
    assert_eq!(&actual[..8], b"abcd\0\0\0\0");
    assert_eq!(sparse.read_at(SINGLE_END - 2, &mut actual[..4])?, 4);
    assert_eq!(&actual[..4], b"efgh");
    assert_eq!(
        sparse.read_at(FIRST_DOUBLE_LEAF_END - 2, &mut actual[..4])?,
        4
    );
    assert_eq!(&actual[..4], b"ijkl");
    assert_eq!(sparse.read_at(FILE_LIMIT - 4, &mut actual)?, 4);
    assert_eq!(&actual[..4], b"\0\0\0Z");
    assert_eq!(sparse.read_at(FILE_LIMIT, &mut actual)?, 0);
    if !created {
        #[cfg(feature = "multi-group-fixture")]
        for number in 0..8_u8 {
            let path = alloc::format!("/lost+found/extra-{number}");
            let mut contents = [0xff; 1];
            assert_eq!(fs.open(&path)?.read_at(0, &mut contents)?, 1);
            assert_eq!(contents, [number]);
            fs.remove_file(&path, TIME)?;
        }
        for _ in 0..2 {
            let mut reclaim = fs.create("/reclaim", TIME)?;
            reclaim.write_at(SINGLE_END, b"ab", TIME)?;
            reclaim.write_at(FIRST_DOUBLE_LEAF_END, b"cd", TIME)?;
            reclaim.set_len(SINGLE_END + 1, TIME)?;
            reclaim.set_len(FIRST_DOUBLE_LEAF_END + 2, TIME)?;
            assert_eq!(reclaim.read_at(SINGLE_END, &mut actual[..2])?, 2);
            assert_eq!(&actual[..2], b"a\0");
            assert_eq!(reclaim.read_at(FIRST_DOUBLE_LEAF_END, &mut actual[..2])?, 2);
            assert_eq!(&actual[..2], b"\0\0");
            reclaim.set_len(SINGLE_END, TIME)?;
            reclaim.write_at(FIRST_DOUBLE_LEAF_END, b"ef", TIME)?;
            fs.remove_file("/reclaim", TIME)?;
        }
        let mut large = fs.open(LARGE)?;
        let mut readback = alloc::vec![0; expected.len()];
        assert_eq!(large.read_at(0, &mut readback)?, expected.len());
        assert_eq!(readback, expected);
        assert_eq!(large.read_at(expected.len(), &mut actual)?, 0);

        // One full indirect block, with a partial write on either side.
        let start = DIRECT_END - 1;
        let patch = [0x5a; 4096 + 2];
        let end = start + patch.len();
        large.write_at(start, &patch, TIME)?;
        let around = &mut readback[start - 1..end + 1];
        assert_eq!(large.read_at(start - 1, around)?, patch.len() + 2);
        assert_eq!(around[0], expected[start - 1]);
        assert_eq!(&around[1..=patch.len()], &patch);
        assert_eq!(around[patch.len() + 1], expected[end]);
        large.write_at(start, &expected[start..end], TIME)?;
    }
    fs.sync()?;
    drop(fs);
    let mut ro = Ext2::mount(dev, Access::ReadOnly)?;
    assert!(matches!(ro.create("/other", TIME), Err(Error::ReadOnly)));
    assert_eq!(
        ro.open("/payload")?.write_at(0, b"x", TIME),
        Err(Error::ReadOnly)
    );
    assert_eq!(
        ro.open("/lost+found/offsets")?
            .read_at(SINGLE_END - 2, &mut actual[..4])?,
        4
    );
    assert_eq!(&actual[..4], b"efgh");
    Ok(if created {
        b"ext2 fixture: created and synced\r\n"
    } else {
        b"ext2 fixture: reboot readback\r\n"
    })
}
