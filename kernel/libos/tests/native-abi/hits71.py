# SPDX-License-Identifier: MPL-2.0
"""Create a disposable instrumented copy, never edit the working tree."""
from pathlib import Path
import argparse
import re
import shutil

p = argparse.ArgumentParser()
p.add_argument("repo", type=Path)
p.add_argument("output", type=Path)
args = p.parse_args()
repo = args.repo.resolve(strict=True)
out = args.output.resolve()
if out.is_relative_to(repo) or out.exists():
    p.error("choose a new sibling directory")
shutil.copytree(repo, out, symlinks=True, ignore=shutil.ignore_patterns(".git", "target"))
kernel = out / "kernel"


def update(path, edit):
    if not path.resolve().is_relative_to(out):
        raise ValueError(path)
    original = path.read_text()
    if "H71_HITS" in original:
        raise ValueError("already instrumented")
    path.write_text(edit(original))


def replace(text, key, value):
    if text.count(key) != 1:
        raise ValueError(key)
    return text.replace(key, value)


items = {
    "deadline-queue": ["insert"],
    "event-wait": ["poll_until"],
    "fd-table": ["get"],
    "io-abi": ["socket_type"],
    "linux-ops": ["clock_gettime_monotonic"],
    "open-file": ["transfer"],
    "task-abi": ["validate"],
    "vm-abi": ["interval"],
    "work-state": ["try_reserve", "take"],
}
for lib, names in items.items():
    def inject(s):
        for name in names:
            match, = re.finditer(r"\bpub fn " + name + r"\b[^{]*\{", s)
            pos = match.end()
            s = s[:pos] + "\nH71_HITS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);\n" + s[pos:]
        return s + """
#[doc(hidden)]
pub static H71_HITS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
"""
    update(kernel / "libs" / lib / "src/lib.rs", inject)
update(kernel / "libos/src/net.rs",
       lambda s: s + "\n#[doc(hidden)]\npub use aster_work_state::H71_HITS;\n")


def report(side):
    fields, values = [], []
    for lib in items:
        crate = "aster_" + lib.replace("-", "_")
        if side == "G" and lib == "work-state":
            crate = "aster_libos::net"
        fields.append(lib + "={}")
        values.append(crate + "::H71_HITS.load(core::sync::atomic::Ordering::Relaxed)")
    return 'ostd::early_println!("H71 ' + side + ' ' + ' '.join(fields) + '", ' + ','.join(values) + ');'


update(kernel / "core/src/syscall/getpid.rs",
       lambda s: replace(s, "let pid =", report("K") + "\n    let pid ="))
update(kernel / "libos/ports/memcached/guest/src/lib.rs",
       lambda s: replace(s, "(39, _) => regs.rax = 1,",
                         "(39, _) => { " + report("G") + " regs.rax = 1; }"))
