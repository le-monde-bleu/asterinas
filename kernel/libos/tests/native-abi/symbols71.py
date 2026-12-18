# SPDX-License-Identifier: MPL-2.0
"""Fail before boot if a shared build cache mixed diagnostic and normal libraries."""
import argparse
from pathlib import Path
import subprocess

p = argparse.ArgumentParser()
p.add_argument("elf", type=Path)
p.add_argument("--diagnostic", action="store_true", help="full K or network + RAMFS G")
a = p.parse_args()
data = subprocess.check_output(["nm", "-C", "--defined-only", a.elf], text=True)
if not data.strip():
    raise SystemExit("need unstripped kernel ELF")
hits = [line.split()[-1] for line in data.splitlines() if "::H71_HITS" in line]
for name in hits:
    print(name)
libs = "deadline_queue event_wait fd_table io_abi linux_ops open_file task_abi vm_abi work_state"
expected = sorted("aster_" + lib + "::H71_HITS" for lib in libs.split()) if a.diagnostic else []
if sorted(hits) != expected:
    raise SystemExit("unexpected counters; rebuild with a separate CARGO_TARGET_DIR")
