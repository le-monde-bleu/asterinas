# SPDX-License-Identifier: MPL-2.0
"""Instrument a disposable Linux source copy. Never use for production builds."""
import sys
from pathlib import Path

root = Path(sys.argv[1]).resolve()
if not (root / ".native-abi-test-copy").is_file() or (root / ".git").exists():
    sys.exit("expected marked test copy without .git")

def edit(p, old, new):
    s = p.read_text()
    assert s.count(old) == 1, old
    p.write_text(s.replace(old, new))

core = root / "kernel/core/src/syscall"
guest = root / "kernel/libos/ports/memcached/guest/src"
# Both closures run inside linux-ops. Keep output bounded in the 10k clock test.
clock = """|| {
    static N: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, core::sync::atomic::Ordering::Relaxed)+1;
    if n <= 16 || n >= 9999 || n % 1000 == 0 {
        ostd::early_println!("AUDIT clock sample={}", n);
    }
    VALUE
}"""
if sys.argv[2] == "K":
    edit(core/"clock_gettime.rs","|| MonotonicClock::get().read_time(),",
         clock.replace("VALUE","MonotonicClock::get().read_time()")+",")
else:
    edit(guest/"lib.rs","aster_libos::time::monotonic,",
         clock.replace("VALUE","aster_libos::time::monotonic()")+",")

# Probe-only rendezvous at the shared read callback, after a stable lookup.
# The worker observes phase 1 before close. Its D2 read releases the original.
barrier = """
    ostd::early_println!("AUDIT read fd={} offset={} len={}", FD, start, len);
    if len == 1 && (10001..=10003).contains(&start) {
        use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        static PHASE: AtomicUsize = AtomicUsize::new(0);
        if start == 10001 { PHASE.store(1, SeqCst); }
        if start == 10003 { PHASE.store(2, SeqCst); }
        let want = if start == 10001 {2} else {1};
        for _ in 0..100000 {
            if PHASE.load(SeqCst) >= want { break; }
            ostd::task::Task::yield_now();
        }
        ostd::early_println!("AUDIT gate offset={} phase={}", start, PHASE.load(SeqCst));
    }
"""
if sys.argv[2] == "K":
    p=core/"pread64.rs"
    edit(p,"|file, start, len| {","|file, start, len| {"+barrier.replace("FD","raw_fd"))
    edit(p,"|file| fs::vfs::notify::on_access(file),",
         """|file| { fs::vfs::notify::on_access(file);
             ostd::early_println!("AUDIT notify offset={}", offset); },""")
else:
    p=guest/"descriptor/sqlite_file.rs"
    edit(p,"|handle, start, length| {","|handle, start, length| {"+barrier.replace("FD","fd").replace("len);","length);").replace("len ==","length =="))
    edit(p,"|_| {},", """|_| { ostd::early_println!("AUDIT trigger offset={}", offset); },""")
