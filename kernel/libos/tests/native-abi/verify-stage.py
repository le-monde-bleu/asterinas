# SPDX-License-Identifier: MPL-2.0
"""Validate lifecycle/rollback acceptances from actual QEMU status and serial."""
import argparse
from pathlib import Path

p = argparse.ArgumentParser()
p.add_argument("case", choices=("parent", "rollback"))
p.add_argument("code", type=int)
p.add_argument("serial", type=Path)
a = p.parse_args()
log = a.serial.read_text(errors="replace")

def check(ok, message):
    if not ok:
        raise SystemExit(message)

check(a.code == 33, f"unexpected QEMU exit {a.code}")
for bad in ("panic", "unsupported syscall", "incomplete teardown",
            "worker failure", "ROLLBACK boot failed"):
    check(bad not in log, bad)
release = "SMP released space=true threads=true"
check(log.count(release) == 1, release)
if a.case == "parent":
    events = ["SMP enter tid=1 cpu=0", "SMP enter tid=2 cpu=1",
              "SMP leave tid=1 cpu=0", "MAIN EXIT worker memory=file=clock=ok",
              "SMP leave tid=2 cpu=1", release]
    positions = [log.index(e) for e in events]
    check(positions == sorted(positions), "parent/survivor order")
else:
    for marker in ("ROLLBACK image=16 stack=16 spaces=released",
                   "ROLLBACK task=16 retries=16 live=0"):
        check(log.count(marker) == 1, marker)
        check(log.index(marker) < log.index(release), "early teardown")
    check(log.count("SMP enter tid=") == 17, "unexpected successful task count")
    check(log.count("SMP leave tid=") == 17, "unbalanced task teardown")
print("PASS", a.case, a.code, a.serial)
