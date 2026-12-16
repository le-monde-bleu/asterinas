# SPDX-License-Identifier: MPL-2.0
"""Validate one four-vCPU --smp-check boot including the actual QEMU exit."""
import argparse
from pathlib import Path

p = argparse.ArgumentParser()
p.add_argument("case", choices=("trap", "normal", "parallel"))
p.add_argument("code", type=int)
p.add_argument("serial", type=Path)
a = p.parse_args()
log = a.serial.read_text(errors="replace")


def require(condition, detail):
    if not condition:
        raise SystemExit(f"{a.serial}: {detail}")


trap = a.case == "trap"
require(a.code == (65 if trap else 33), f"exit {a.code}")
for bad in ("panic", "incomplete teardown", "unsupported syscall"):
    require(bad not in log.lower(), bad)
release = "SMP released space=true threads=true"
require(log.count(release) == 1, release)
for tid in range(1, 5 if a.case == "parallel" else 3):
    enter = f"SMP enter tid={tid} cpu={tid-1}"
    leave = f"SMP leave tid={tid} cpu={tid-1}"
    require(log.count(enter) == log.count(leave) == 1, f"task {tid}")
    require(log.index(enter) < log.index(leave) < log.index(release), leave)
for marker in ("user task 2 stopped with UserException", "SMP worker failure observed"):
    require(log.count(marker) == int(trap), marker)
ok = "PARALLEL OK threads=3" if a.case == "parallel" else "SURVIVOR OK tid=0 clock=ok"
require(ok in log and log.index(ok) < log.index(release), ok)
if trap:
    require(log.index("UserException") < log.index(ok), "survivor before fault")
    require(log.index(release) < log.index("SMP worker failure observed"), "early failure")
print("PASS", a.case, a.code, a.serial)
