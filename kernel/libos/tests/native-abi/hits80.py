# SPDX-License-Identifier: MPL-2.0
"""Create a diagnostic copy. Never share its target directory with ordinary builds."""
import shutil
import sys
from pathlib import Path

src, dst = (Path(p).resolve() for p in sys.argv[1:])
if dst.exists() or dst.is_relative_to(src):
    raise ValueError("choose a fresh sibling path")
shutil.copytree(src, dst, symlinks=True, ignore=shutil.ignore_patterns("target", ".git"))
kernel = dst / "kernel"
lib = kernel / "libs/fd-table/src/lib.rs"
s = lib.read_text()
points = dict(reserve="let source = snapshot(table);",
              publish="let fd = self.fd.take().unwrap();",
              abort="self.owner.with(|table, _| table.cancel(fd));",
              lookup="self.get(fd).map(Descriptor::object)",
              dup="let entry = fresh(self.opened(fd)?.clone());",
              retire="self.0.on_close(&self.1);")
for name, key in points.items():
    assert s.count(key) == 1, key
    counter = "H80_" + name.upper()
    s = s.replace(key, f"{counter}.fetch_add(1, core::sync::atomic::Ordering::Relaxed);\n{key}")
    s += f"\npub static {counter}: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);\n"
lib.write_text(s)

for side, file, key in [
    ("K", kernel / "core/src/syscall/getpid.rs", "let pid ="),
    ("G", kernel / "libos/ports/memcached/guest/src/lib.rs", "(39, _) => regs.rax = 1,"),
]:
    fmt = " ".join(name + "={}" for name in points)
    args = ",".join("aster_fd_table::H80_" + name.upper() +
                    ".load(core::sync::atomic::Ordering::Relaxed)" for name in points)
    report = f'ostd::early_println!("H80 {side} {fmt}", {args});'
    s = file.read_text()
    assert s.count(key) == 1
    repl = report + key if side == "K" else "(39, _) => { " + report + " regs.rax = 1; }"
    file.write_text(s.replace(key, repl))
