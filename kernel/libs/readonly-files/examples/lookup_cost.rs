// SPDX-License-Identifier: MPL-2.0

use std::{env, fs, hint::black_box, time::Instant};

use aster_readonly_files::{Archive, ReadOnlyFiles};

fn main() {
    let mut args = env::args().skip(1);
    let archive_bytes = fs::read(args.next().expect("archive")).unwrap();
    let repeat: usize = args.next().expect("repeat count").parse().unwrap();
    let paths: Vec<_> = args.collect();
    assert!(repeat > 0 && !paths.is_empty());
    let archive = Archive::new(&archive_bytes).unwrap();
    let started = Instant::now();
    let index = archive.index().unwrap();
    let build = started.elapsed().as_nanos();
    println!(
        "archive_bytes={} indexed_payload_bytes={} index_ns={build}",
        archive_bytes.len(),
        index.payload_bytes()
    );

    for path in paths {
        assert_eq!(
            archive.read(&path).unwrap().as_deref(),
            index.lookup(&path).unwrap()
        );
        let started = Instant::now();
        for _ in 0..repeat {
            black_box(archive.read(black_box(&path)).unwrap());
        }
        let scan = started.elapsed().as_nanos();
        let started = Instant::now();
        for _ in 0..repeat {
            black_box(index.lookup(black_box(&path)).unwrap());
        }
        let indexed = started.elapsed().as_nanos();
        println!("path={path} requests={repeat} scan_ns={scan} indexed_ns={indexed}");
    }
}
