# SPDX-License-Identifier: MPL-2.0
"""Pause the first sequential write only in a disposable guest source copy."""
from pathlib import Path
import sys

p = Path(sys.argv[1]) / "guest/src/descriptor/sqlite_file.rs"
s = p.read_text()
key = "    let handle = object.sqlite.as_ref()?;"
assert s.count(key) == 1
p.write_text(s.replace(key, key + """
    static FIRST: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
    if write && FIRST.swap(false, core::sync::atomic::Ordering::SeqCst) {
        assert!(_files.table.try_lock().is_some());
        assert!(handle.try_lock().is_some());
        space.writer(address + 1, 1).unwrap().write_val(&1u8).unwrap();
        while space.reader(address + 2, 1).unwrap().read_val::<u8>().unwrap() == 0 {
            ostd::task::Task::yield_now();
        }
        ostd::early_println!("ALIAS resumed old handle");
    }"""))
