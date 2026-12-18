# SPDX-License-Identifier: MPL-2.0
"""Validate the H8 closeout archive together with the first H8 evidence set."""
import csv
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

if not __debug__:
    raise SystemExit("assertions required")
root = Path(sys.argv[1]).resolve()
base = root.parent / "H8-01"
subprocess.run([sys.executable, "-B", Path(__file__).with_name("verify80.py"), base], check=True)


def read(name):
    return (root / name).read_text(encoding="utf8", errors="replace")


def ordered(log, *markers):
    pos = -1
    for marker in markers:
        assert log.count(marker) == 1 and log.index(marker) > pos, marker
        pos = log.index(marker)


for name, sha in json.loads(read("manifest.json"))["evidence"].items():
    assert hashlib.sha256((root / name).read_bytes()).hexdigest() == sha, name
edges = read("audit/edges.csv")
assert edges == (base / "after/edges.csv").read_text(encoding="utf8")
assert len(list(csv.DictReader(edges.splitlines()))) == 140
images = {p: h for h, p in (line.split() for line in read("images.sha256").splitlines())}
for name in ("H81Before", "H81After", "H81Ctl"):
    assert images[name + "/guest/memcached"] == images["Flags81"]
assert images["K81/iso_root/boot/asterinas-osdk-bin"] == images["K81Flags81/boot/asterinas-osdk-bin"]
assert images["K81Flags81/boot/linux-initramfs.cpio.gz"] == images["Flags81.gz"]
assert images["Flags81root/bin/sqlite-txn"] == images["Flags81"]
flags = "FLAGS PASS alias independent reuse"
assert flags in read("flags-linux.out")
for case, marker in {
    "K81Flags81": flags, "H81Before": "FLAGS FAIL", "H81After": flags, "H81Ctl": flags,
    "H81Life": "H8 PASS cancel=64", "H81Q": "SUITE OK", "H81Roll": "ROLLBACK task=16",
}.items():
    code = 65 if case == "H81Before" else 33
    assert re.search(rf"^{case} .* rc={code} ", read("status"), re.M), case
    log = read(case + ".log")
    assert marker in log and "panic" not in log.lower(), case
    assert ("HS EXIT 0" if case.startswith("K") else "SMP released space=true threads=true") in log
assert "FLAGS after ioctl=2\n" in read("H81Before.log")
assert "LIMIT OK" in read("H81Q.log")
assert "ROLLBACK task=16 retries=16 live=0" in read("H81Roll.log")
assert "ROLLBACK image=16 stack=16 spaces=released" in read("H81Roll.log")
assert re.search(r"Complete requests:\s+1000\b", read("Ng.out"))
assert re.search(r"Failed requests:\s+0\b", read("Ng.out"))
assert "post-load content verified" in read("Ng.out")
assert "Verification Hash: 111130 1e792c9db61996c477b8ab5ce2d690052e8dae74824a430a" in read("SQL.serial")
assert "SQLITE_BENCH_END 0 " in read("SQL.serial")
for mode in ("trap", "normal"):
    for suffix in ("", "2", "3"):
        name = "FD" + mode + suffix
        log = read(name + ".serial")
        out = read(name + ".out")
        fault = mode == "trap"
        assert "PASS joint " + mode in out and ("exit 65" if fault else "exit 33") in out
        assert "panic" not in log.lower() and log.count("UserException") == int(fault)
        ordered(log, "JOINT published tid=2 segment=live",
                *(["user task 2 stopped with UserException"] if fault else []),
                "FD81 retired=true pending=true", "JOINT exit tid=2 pending=1 owner=dropped",
                "FD81 survivor old=A new=B slots=3,4 closed",
                "SURVIVOR OK tid=0 clock=ok", "SMP released space=true threads=true",
                "JOINT detached pending=1 segment=live", "JOINT drained discarded=1 segment=released",
                "JOINT followup bytes=4096 verified")
assert "PASS joint trap" in read("Legacy.out") and "FD81" not in read("Legacy.serial")
for name in ("F0123", "F3210", "F2031", "Pair"):
    order = "2031" if name == "Pair" else name[1:]
    case = "normal" if name == "Pair" else "trap"
    out = read(name + ".out")
    assert f"PASS multi {case} {order}" in out
    for phase in ("IRQ", "COMPLETE", "OBSERVED"):
        assert phase + " " + str(list(map(int, order))) in out
    log = read(name + ".serial")
    assert log.count("MULTI ack") == 4 and "MULTI survivor clock=ok masks=3,3 tids=clear" in log
for name, mode in (("E", "write50"), ("Race", "race"), ("Ng", "nginx"),
                   ("SQL", "sqlite-speedtest"), ("Mem", "network")):
    assert "PASS " + mode in read(name + ".out"), name
ordered(read("Race.serial"), "PIN old", "REUSED fd=3", "RESUME old", "RACE old=1/65 new=1/66")
for name in ("data", "inode", "flush"):
    log = read(name + ".serial")
    assert "PASS fault" in read(name + ".out") and "RETRY result=-1 errno=5" in log
    assert "EXT2 final owner finished" not in log and "SQLite ext2 shutdown failed: -5" in log
for name in ("H81Ctl", "H81Final", "H81FDtrap", "H81Mem", "H81SQL", "H81Err"):
    deps = read(name + ".deps")
    assert "aster-fd-table " in deps and "aster-core " not in deps
print("H8 closeout OK")
