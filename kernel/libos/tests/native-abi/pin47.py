# SPDX-License-Identifier: MPL-2.0
"""Instrument a disposable copy of the port. Never patch the production tree."""
from pathlib import Path
import sys

src = Path(sys.argv[1]) / "guest/src"


def patch(path, key, replacement):
    path = src / path
    text = path.read_text()
    assert text.count(key) == 1, key
    path.write_text(text.replace(key, replacement))


patch("descriptor.rs", "pub struct Files {", """
static STEP: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

impl Files {
    pub(super) fn test_step(&self, step: usize) -> usize {
        use core::sync::atomic::Ordering::SeqCst;
        if step != 99 {
            STEP.store(step, SeqCst);
        }
        STEP.load(SeqCst)
    }

    pub(super) fn test_pause(&self, step: usize) {
        use core::sync::atomic::Ordering::SeqCst;
        if STEP.load(SeqCst) == step {
            assert!(self.table.try_lock().is_some());
            ostd::early_println!("LOCK free step={}", step);
            STEP.store(100 + step, SeqCst);
            while STEP.load(SeqCst) == 100 + step {
                ostd::task::Task::yield_now();
            }
        }
    }
}
pub struct Files {""")
patch("lib.rs", "match (regs.rax, arg0) {", """match (regs.rax, arg0) {
                (0x7f47, step) => regs.rax = threads.files.test_step(step),""")
for path, needle, hook in [
    ("descriptor/sqlite_file.rs", "let handle = self.sqlite.lock().open(", "self.test_pause(1);"),
    ("descriptor.rs", "transferred += received;", "self.test_pause(2);"),
    ("descriptor.rs", "let event = if operation == 2 {", "self.test_pause(3);"),
    ("lib.rs", "if let Some(ready) = descriptor::Files::ready(", "self.files.test_pause(4);"),
    ("select.rs", "let sources: Vec<_> =", "threads.files.test_pause(5);"),
    ("descriptor/sqlite_file.rs", "for handle in handles {", "self.test_pause(6);"),
    ("descriptor/sqlite_file.rs", "let snapshot = file.lock().snapshot();", "self.test_pause(7);"),
]:
    patch(path, needle, hook + "\n        " + needle)
