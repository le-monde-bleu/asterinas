# SPDX-License-Identifier: MPL-2.0
"""Check the H8.5 paired experiments and safety regressions offline."""
import csv
import hashlib
import json
from pathlib import Path
import re
import sys

if not __debug__:
    raise SystemExit("assertions required")
root = Path(sys.argv[1])


def read(name):
    return (root / name).read_text(encoding="utf8", errors="replace")


def ordered(log, *markers):
    pos = -1
    for marker in markers:
        assert log.count(marker) == 1 and log.index(marker) > pos, marker
        pos = log.index(marker)


def success(case, *markers):
    log = read(case + ".log")
    assert re.search(rf"^{case} .* rc=33 ", read("status"), re.M), case
    assert all(x in log for x in markers), case
    assert "panic" not in log.lower() and " FAIL" not in log, case
    assert ("HS EXIT 0" if case.startswith("K") else "SMP released space=true threads=true") in log, case
    return log


for name, sha in json.loads(read("manifest.json"))["evidence"].items():
    assert hashlib.sha256((root / name).read_bytes()).hexdigest() == sha, name
assert len(list(csv.DictReader(read("audit/edges.csv").splitlines()))) == 140
assert hashlib.sha256((root / "audit/edges.csv").read_bytes()).hexdigest() == (
    "f0a6cc7a98ab126b5b7cabda8678ece8d3f286e5c14bce3a150977e64379b186")
images = {p: h for h, p in (line.split() for line in read("images.sha256").splitlines())}
for k in ("K81", "K85", "K85D"):
    assert images[k + "S85/boot/asterinas-osdk-bin"] == images[k + "/iso_root/boot/asterinas-osdk-bin"]
    assert images[k + "S85/boot/linux-initramfs.cpio.gz"] == images["S85.gz"]
assert images["S85root/bin/sqlite-txn"] == images["S85"]
for g in ("V85Old", "V85S", "V85D"):
    assert images[g + "/guest/memcached"] == images["S85"]
fault = "O85 fault next=-1 errno=11 value=0"
for name in ("K81S85", "K85S85", "K85DS85", "V85S", "V85D", "select-linux.out"):
    log = read(name) if name.endswith(".out") else success(name)
    ordered(log, "O85 file OK", "O85 fault ready=0", fault, "O85 event OK")
    if name in ("K85DS85", "V85D"):
        hits = re.findall(r"H85 [KG] plan=(\d+) run=(\d+) consume=(\d+) add=(\d+) ready=(\d+)",
                          log.split("O85 begin")[1])
        assert len(hits) == 2 and all(int(b) > int(a) for a, b in zip(*hits))
    else:
        assert "H85 " not in log
success("V85Old", "O85 fault ready=1", "O85 fault next=8 errno=0 value=7")
for case in ("K85T85", "T85both", "T85batch", "V85Prior", "second-linux.out"):
    log = read(case) if case.endswith(".out") else success(case)
    ordered(log, "P85 partial=1536", "P85 write=1536", "P85 overflow errno=22",
            "P85 append first=X pos=4097 size=4098" if case in ("K85T85", "second-linux.out")
            else "P85 append unsupported", "P85 precheck next=8 value=1", "P85 PASS count=256")
for case in ("K81N85", "K85N85"):
    success(case, "NOTIFY six events OK")
for case in ("K85Flags81", "H85Ctl"):
    success(case, "FLAGS PASS alias independent reuse")
for case in ("K85Life80", "H85Life"):
    success(case, "H8 PASS cancel=64 dup=64 independent=64 reuse=64 flags=64")
success("K85Limit80", "FD limits rollback dup2 lock fork OK")
success("K85Write80", "WRITE boundaries OK", "WRITE two writers truncate reuse last-close OK")
success("K85H70retire", "RETIRE target=32 poller=32 stale=0 fresh=64 OK")
success("H85Q", "SUITE OK", "LIMIT OK", "SQLITE_ELF_OK")
success("H85Roll", "ROLLBACK task=16 retries=16 live=0", "ROLLBACK image=16 stack=16 spaces=released")
for name, n in (("protocol", 2), ("state", 3), ("slots", 4), ("lifetime", 2)):
    assert f"ok. {n} passed; 0 failed" in read(name + ".out")
for name, bits in dict(only="00010", read="10000", file="11000", map="11100",
                       both="11010", poll="11011", batch="11010").items():
    case = ("O85" if name == "only" else "C85") + name
    assert images[case + "/guest/memcached"] == images["M85"]
    success(case, "M85 PASS file={} write={} map={} event={} poll={}".format(*bits))
    deps = read(name + ".features")
    assert all(bad not in deps for bad in ("aster-core ", "smoltcp ", "aster-ext2 "))
    flags = next(line for line in deps.splitlines() if line.startswith("aster-file "))
    assert ("regular" in flags) == (bits[0] == "1")
    assert ("eventfd" in flags) == (bits[3] == "1")
    for flag, bit in zip(("file-write", "file-map", "epoll"), (bits[1], bits[2], bits[4])):
        assert (flag in deps.splitlines()[0]) == (bit == "1")
for case, size, count in (("D85both", 4096, 1), ("D85batch", 1024, 4)):
    log = success(case, "COPY85 n=6 chunk=6 staging=4096")
    assert log.count(f"COPY85 n=4096 chunk={size} staging=4096") == count
for case, count in (("K85", 0), ("V85S", 0), ("K85D", 5), ("V85D", 5)):
    assert re.search(rf"^{case}/.*\ndiag {count} ", read("symbols"), re.M)

assert re.search(r"Complete requests:\s+1000\b", read("Ng.out"))
assert re.search(r"Failed requests:\s+0\b", read("Ng.out"))
assert "post-load content verified" in read("Ng.out")
assert "Verification Hash: 111130 1e792c9db61996c477b8ab5ce2d690052e8dae74824a430a" in read("SQL.serial")
assert "SQLITE_BENCH_END 0 " in read("SQL.serial")
for mode in ("trap", "normal"):
    for suffix in ("",):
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
                   ("SQL", "sqlite-speedtest")):
    assert "PASS " + mode in read(name + ".out"), name
ordered(read("Race.serial"), "PIN old", "REUSED fd=3", "RESUME old", "RACE old=1/65 new=1/66")
for name in ("data", "inode", "flush"):
    log = read(name + ".serial")
    assert "PASS fault" in read(name + ".out") and "RETRY result=-1 errno=5" in log
    assert "EXT2 final owner finished" not in log and "SQLite ext2 shutdown failed: -5" in log
print("H8.5 verification OK")
