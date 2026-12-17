# SPDX-License-Identifier: MPL-2.0
"""Force overlapping closes and one synthetic flush failure in a test copy."""
from pathlib import Path
import sys

p = Path(sys.argv[1]) / "guest/src/descriptor.rs"
s = p.read_text()
for needle, replacement in [
    ("pub fn close(table: &Mutex<Self>, fd: i32) -> isize {", """
    pub fn close(table: &Mutex<Self>, fd: i32) -> isize {
        use core::sync::atomic::{AtomicUsize, Ordering};
        static STEP: AtomicUsize = AtomicUsize::new(0);"""),
    ("if entry.closing.is_some() {", """if entry.closing.is_some() {
                STEP.store(1, Ordering::SeqCst);"""),
    ("let result = pin.lock().flush_pending();", """
            let result = if STEP.load(Ordering::SeqCst) < 2 {
                while STEP.load(Ordering::SeqCst) == 0 {
                    ostd::task::Task::yield_now();
                }
                STEP.store(2, Ordering::SeqCst);
                ostd::early_println!("CLOSE injected EIO after contention");
                Err(-5)
            } else {
                let flushed = pin.lock().flush_pending();
                if STEP.fetch_add(1, Ordering::SeqCst) == 3 {
                    // Model a future replacement hook. Same descriptor and
                    // same open object, but the old closer owns no reservation.
                    let mut guard = table.lock();
                    let mut same = guard.entries.remove(fd as usize).unwrap();
                    same.closing = None;
                    let key = fd as usize;
                    assert!(guard.entries.install(same, key..key+1).is_ok());
                    drop(guard);
                    ostd::early_println!("CLOSE reinstalled same handle");
                }
                flushed
            };"""),
]:
    assert s.count(needle) == 1
    s = s.replace(needle, replacement)
p.write_text(s)
