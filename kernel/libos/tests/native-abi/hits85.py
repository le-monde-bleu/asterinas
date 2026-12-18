# SPDX-License-Identifier: MPL-2.0
"""Instrument a separate tree, never share its build directory with production."""
from pathlib import Path
import shutil
import sys

src, dst = (Path(arg).resolve() for arg in sys.argv[1:])
if dst.exists() or dst.is_relative_to(src):
    raise SystemExit("require a new directory outside source")
shutil.copytree(src, dst, symlinks=True, ignore=shutil.ignore_patterns(".git", "target"))
kernel = dst / "kernel"
file = kernel / "libs/file/src/lib.rs"
guest = kernel / "libos/ports/memcached/guest/src"


def change(path, token, new):
    text = path.read_text()
    if text.count(token) != 1:
        raise ValueError(token)
    path.write_text(text.replace(token, new))


sites = {
    "plan": "if self.path_only",
    "run": "match self {",
    "consume": "if *counter == 0",
    "add": "if value > MAX",
    "ready": "Ready { read:",
}
for name, key in sites.items():
    tag = "H85_" + name.upper()
    change(file, key, f"crate::{tag}.fetch_add(1, core::sync::atomic::Ordering::Relaxed);\n{key}")
    with file.open("a") as f:
        f.write(f"\npub static {tag}: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);\n")
for side, source, key in [
    ("K", kernel / "core/src/syscall/getpid.rs", "let pid ="),
    ("G", guest / "lib.rs", "(39, _) => regs.rax = 1,"),
]:
    fmt = " ".join(n + "={}" for n in sites)
    args = ",".join("aster_file::H85_" + n.upper() +
                    ".load(core::sync::atomic::Ordering::Relaxed)" for n in sites)
    emit = f'ostd::early_println!("H85 {side} {fmt}", {args});'
    change(source, key, emit + key if side == "K" else "(39, _) => { " + emit + " regs.rax = 1; }")
change(guest / "descriptor/sqlite_file.rs", "for chunk in bytes[..n].chunks(batch) {",
       'for chunk in bytes[..n].chunks(batch) {\n'
       'ostd::early_println!("COPY85 n={} chunk={} staging={}", n, chunk.len(), bytes.len());')
