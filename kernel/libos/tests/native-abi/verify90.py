# SPDX-License-Identifier: MPL-2.0
"""Offline checks for a complete H9-01 evidence directory."""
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


def ordered(log, *items):
    pos = -1
    for item in items:
        assert log.count(item) == 1 and log.index(item) > pos, item
        pos = log.index(item)


def boot(case, *items):
    assert re.search(rf"^{case} .* rc=33 ", read("status"), re.M), case
    log = read(case + ".log")
    assert all(item in log for item in items), case
    assert "panic" not in log.lower() and " FAIL" not in log, case
    assert ("HS EXIT 0" if case.startswith("K") else "SMP released space=true threads=true") in log


manifest = json.loads(read("manifest.json"))
for path, digest in manifest["evidence"].items():
    assert hashlib.sha256((root / path).read_bytes()).hexdigest() == digest, path
assert manifest["evidence"]["audit/edges.csv"] == (
    "f0a6cc7a98ab126b5b7cabda8678ece8d3f286e5c14bce3a150977e64379b186")
images = {p: h for h, p in (row.split() for row in read("images.sha256").splitlines())}
assert images["V90"] == images["V90root/bin/sqlite-txn"] == images["G90V90/guest/memcached"]
assert images["V90.gz"] == images["K90V90/boot/linux-initramfs.cpio.gz"]
assert images["K90/iso_root/boot/asterinas-osdk-bin"] == images["K90V90/boot/asterinas-osdk-bin"]
for case, elf in (("G90Path", "GP90"), ("G90GP90", "GP90"), ("G90Ng", "H64/nginx.elf"),
                  ("G90SQL", "H64/sqlite-speedtest.elf"), ("H90R", "cutRECOVER"), ("H90C", "cutDIRTY")):
    assert images[case + "/guest/memcached"] == images[elf], case
marker = "V90 PASS exclusive=12 seek=12 unlink=12 reuse=12"
assert marker in read("linux.out")
for name in ("K90V90", "G90V90"):
    boot(name, marker)
for name in ("K90KP90", "G90GP90"):
    boot(name, "PATH owner close reopen OK", "PATH full residual=0", "PATH ranges stat rollback OK")
boot("G90Cap90", "CAP ENOSPC=128 EFBIG=2 recovery OK")
boot("G90File90", "H42 unlink identity sync OK")
boot("G90Q", "SUITE OK", "LIMIT OK", "SQLITE_ELF_OK")
boot("G90Roll", "ROLLBACK image=16 stack=16 spaces=released", "ROLLBACK task=16 retries=16 live=0")
boot("K90Life80", "H8 PASS cancel=64")
boot("K90Flags81", "FLAGS PASS alias independent reuse")
boot("K90Limit80", "FD limits rollback dup2 lock fork OK")
boot("K90Write80", "WRITE boundaries OK")
boot("K90N85", "NOTIFY six events OK")
boot("K90S85", "O85 fault ready=0", "O85 event OK")
assert "ok. 4 passed; 0 failed" in read("unit.out")
for name, mode in (("E", "write50"), ("Full", "full"), ("Path", "path49"), ("locks", "locks"),
                   ("race", "race"), ("alias48", "alias48"), ("Recover", "recover")):
    assert "PASS " + mode in read(name + ".out"), name
    log = read(name + ".serial")
    assert log.count("EXT2 final owner finished") == 1 and "panic" not in log.lower(), name
ordered(read("race.serial"), "PIN old", "REUSED fd=3", "RESUME old", "RACE old=1/65 new=1/66")
ordered(read("alias48.serial"), "ALIAS resumed old handle", "ALIAS old=BAC new=N! OK")
ordered(read("locks.serial"), *(f"LOCK free step={i}" for i in range(1, 8)))
for name in ("data", "inode", "flush"):
    log = read(name + ".serial")
    assert "PASS fault" in read(name + ".out") and "RETRY result=-1 errno=5" in log
    ordered(log, "WRITEBACK error OK", "SQLite ext2 shutdown failed: -5")
    assert "EXT2 final owner finished" not in log
ordered(read("Dirty.serial"), "COMMIT 42", "UNCOMMITTED 99 cacheflush")
assert "PASS crash" in read("Dirty.out") and "not clean" in read("dirty-state")
for name, error in (("Refuse", -5), ("Deny", -22)):
    assert f"PASS rejected {error}" in read(name + ".out")
    assert "TASK begin" not in read(name + ".serial")
ordered(read("Recover.serial"), "reopen rc=0 seen=2", "RECOVER integrity OK", "EXT2 final owner finished")
assert "PASS sqlite-speedtest" in read("SQL.out") and "SQLITE_BENCH_END 0 " in read("SQL.serial")
assert "111130 1e792c9db61996c477b8ab5ce2d690052e8dae74824a430a" in read("SQL.serial")
assert "PASS nginx" in read("Ng.out") and "post-load content verified" in read("Ng.out")
assert re.search(r"Complete requests:\s+1000\b", read("Ng.out"))
assert re.search(r"Failed requests:\s+0\b", read("Ng.out"))
matrix = read("matrix.out")
modes = set(re.findall(r"^PASS (\S+) ", matrix, re.M))
assert modes == set(read("modes").split())
assert len(re.findall("^REJECT ", matrix, re.M)) == 11
for name in modes:
    tree = read("matrix/" + name + ".tree")
    assert "aster-core " not in tree
    assert ("aster-vfs " in tree) == ("aster-open-file " in tree)
    if name.startswith("nginx"):
        assert "aster-vfs " in tree and "aster-ext2 " not in tree
        assert "sqlite" not in read("matrix/" + name + ".features").splitlines()[0].split(") ")[-1]
assert "aster-vfs " not in read("matrix/object-event.tree")
nginx = read("nginx.actual").splitlines()[0]
assert nginx.startswith("aster-libos-nginx ") and "sqlite" not in nginx
assert all(feature in nginx for feature in ("file-service", "ram-file", "static-assets"))
assert "aster-ext2 " not in read("G90Ng.deps")
assert "aster-ext2 " in read("G90E.deps") and "aster-bigtcp " not in read("G90Q.deps")
print("H9 verification OK", len(modes), "profiles")
