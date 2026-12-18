# SPDX-License-Identifier: MPL-2.0
"""Verify an H8 evidence directory independently of the VM."""
import csv
import hashlib
import json
from pathlib import Path
import re
import sys

if not __debug__:
    raise SystemExit("assertions required")
root = Path(sys.argv[1])


def read(path):
    return (root / path).read_text(encoding="utf8", errors="replace")


for path, digest in json.loads(read("manifest.json"))["evidence"].items():
    assert hashlib.sha256((root / path).read_bytes()).hexdigest() == digest, path

assert read("before/edges.csv") == read("after/edges.csv")
assert len(list(csv.DictReader(read("after/edges.csv").splitlines()))) == 140
assert "4 passed; 0 failed" in read("slots.out")
assert "2 passed; 0 failed" in read("lifetime.out")
life = "H8 PASS cancel=64 dup=64 independent=64 reuse=64 flags=64"
assert life in read("linux.out")
checks = {
    "K81Life80": life, "K82Life80": life, "G80": life, "G82": life,
    "K81Limit80": "FD limits rollback dup2 lock fork OK",
    "K81Write80": "WRITE two writers truncate reuse last-close OK",
    "K81H70retire": "stale=0 fresh=64 OK",
    "G80N": "HIT done", "G80Q": "SUITE OK",
}
for case, marker in checks.items():
    log = read(case + ".log")
    assert marker in log and "panic" not in log.lower(), case
    assert ("HS EXIT 0" if case.startswith("K") else
            "SMP released space=true threads=true") in log, case
    assert re.search("^" + case + " .* rc=33", read("status"), re.M), case
    if case not in ("K82Life80", "G82"):
        assert "H80 " not in log, case
assert "LIMIT dup=4,5,-1 errno=24" in read("G80Q.log")
assert "FD exec OK" in read("K81Limit80.log")
symbols = read("symbols").splitlines()
counts = {}
for row in symbols:
    if row.endswith(".elf"):
        image = row.split("/")[0]
        counts[image] = 0
    else:
        assert "H80_" in row
        counts[image] += 1
assert counts == {"K81": 0, "K82": 6, "G80": 0, "G82": 6}
images = {p: h for h, p in (row.split() for row in read("images.sha256").splitlines())}
for name in ("G80", "G82"):
    assert images[name + "/guest/memcached"] == images["Life80"]
for side, case in [("K", "K82Life80"), ("G", "G82")]:
    # The K init shell also calls getpid before starting the test binary.
    log = read(case + ".log").split(life)[0]
    lines = re.findall("H80 " + side + " (.*)", log)[-2:]
    a, b = [dict((k, int(v)) for k, v in re.findall(r"(\w+)=(\d+)", line)) for line in lines]
    delta = {k: b[k] - a[k] for k in a}
    print(side, delta)
    assert delta["lookup"] > 0 and delta["dup"] == 64
    assert delta["reserve"] == 256 and delta["publish"] == 192
    assert delta["abort"] == 64 and delta["retire"] == 256
for case, mode in [("W", "write50"), ("R", "race"), ("Mem", "network"),
                   ("data", "fault"), ("inode", "fault"), ("flush", "fault")]:
    log = read(case + ".serial")
    assert "PASS " + mode in read(case + ".out"), case
    assert "panic" not in log.lower() and "DMA remapping enabled" in log, case
    if mode == "fault":
        assert "RETRY result=-1 errno=5" in log and "EXT2 final owner finished" not in log
    if mode == "race":
        assert log.index("PIN old") < log.index("REUSED fd=3") < log.index("RESUME old")
        assert "RACE old=1/65 new=1/66" in log
for deps in root.glob("*.deps"):
    assert "aster-fd-table " in read(deps.name) and "aster-core " not in read(deps.name)
assert len(list(root.glob("*.deps"))) >= 8
print("H8 evidence OK")
