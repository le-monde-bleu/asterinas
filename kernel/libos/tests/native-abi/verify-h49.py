# SPDX-License-Identifier: MPL-2.0
"""Replay H4.9 evidence. Run verify.py ASTERINAS [H4-08] with Python 3.9+."""
import hashlib
from pathlib import Path
import sqlite3
import subprocess as sp
import sys
import tarfile

if not __debug__:
    raise SystemExit("assertions must be enabled")
repo = Path(sys.argv[1]).resolve()
root = Path(sys.argv[2]).resolve() if len(sys.argv) > 2 else Path(__file__).resolve().parent
p = root / "F51proof"
rev = (root / "revision.txt").read_text().strip()


def git(*args):
    return sp.check_output(["git", "-C", repo, *args])


def read(path):
    return (p / path).read_text(errors="replace", encoding="utf-8")


def has(log, *keys):
    for key in keys:
        assert key in log, (key, log[-200:])


def case(name, mode):
    report = read(name + "/report")
    assert report.strip().endswith("PASS " + mode), name
    log = read(name + "/serial")
    assert "panicked" not in log
    return log


files = {}
for line in read("source.sha256").splitlines():
    digest, path = line.split()
    assert hashlib.sha256(git("show", rev + ":" + path)).hexdigest() == digest, path
    files[path] = digest
v = "kernel/libos/tests/native-abi/verify-h49.py"
assert git("show", rev + ":" + v) == Path(__file__).read_bytes().replace(b"\r\n", b"\n")
assert set(git("diff", "--name-only", "7078d96c0", rev).decode().split()) == set(files) | {v}
desc = git("show", rev + ":kernel/libos/ports/memcached/guest/src/descriptor.rs")
for legacy in [b"Slot::reserved", b"object: Option<Arc<Object>>", b"fn free_slots("]:
    assert legacy not in desc
has(read("source-audit"), "reserve(0..limit)", "reserve(3..limit)", "writeback::retire",
    "Arc::try_unwrap", "finish_sqlite", "aster_open_file::Position")
matrix = read("matrix/results").splitlines()
assert len(set(matrix)) == len(matrix) == 16
for item in matrix:
    name, status = item.split()
    tree = read("matrix/" + name + ".tree")
    assert status == "PASS" and "aster-core " not in tree
    has(read("matrix/" + name + ".check"), "Finished")
    if name in ("sqlite", "sqlite-ext2", "ext2-recovery-check"):
        has(tree, "aster-fd-table", "aster-open-file", "aster-linux-ops")
for name, msg in [("sqlite-common", "requires a storage backend"),
                  ("clock,sqlite", "without storage and network"),
                  ("sqlite,sqlite-ext2", "single SQLite backend")]:
    has(read("matrix/reject-" + name + ".log"), msg)
for name in ("Z51K", "Z51GFile", "F51big", "Z51Net", "Z51Clock"):
    symbols = read(name + ".nm")
    assert ("aster_core::" in symbols) == (name == "Z51K")
    if name in ("Z51K", "Z51GFile", "F51big"):
        has(symbols, "aster_fd_table::", "aster_open_file::", "aster_linux_ops::")
hashes = ["111130 1e792c9db61996c477b8ab5ce2d690052e8dae74824a430a",
          "826556 2ef302098d252181c4cb98b84a8a332a8e98506910393697"]
release = "SMP released space=true threads=true"
boots = {s.split()[0]: s for s in read("status").splitlines()}
assert len(boots) == 28
for name, status in boots.items():
    log = read("log/" + name + ".log")
    has(status, "rc=33")
    has(log, "HS EXIT 0" if name.startswith("Z51K") else release)
    assert "panicked" not in log
for size, (k, g) in enumerate([("speed44", "Small"), ("scale45", "Big")]):
    has(read("linux" + k), hashes[size], "H44 integrity ok")
    for i in range(1, 4 if size == 0 else 2):
        for n in ("K" + k, "G" + g):
            has(read(f"log/Z51{n}-{i}.log"), hashes[size], "H44 integrity ok")
for i in range(1, 4):
    for n in ("Kh4test", "GFile"):
        has(read(f"log/Z51{n}-{i}.log"), "H41 path stat lock OK", "H42 unlink identity sync OK")
    has(read(f"log/Z51GCap-{i}.log"), "CAP ENOSPC=128 EFBIG=2 recovery OK")
for n in ("Kp9N", "GSuite"):
    has(read(f"log/Z51{n}-1.log"), "CLOCK HIGH OK", "H03 END failures=0", "CROSS_END failures=0",
        "FD POSITION OK", "FD RIGHTS OK", "FD EVENTS OK", "FIX OK sum=2016 calls=15 pages=12 headers=2",
        "SQLITE_ELF_OK", "LIMIT OK", "SUITE OK")
for k, g, marker in [("k49f", "Path", "PATH ranges stat rollback OK"),
                     ("open48", "Open", "OPEN progress OK"), ("write50", "Write", "WRITE boundaries OK")]:
    for n in ("K" + k, "G" + g):
        has(read(f"log/Z51{n}-1.log"), marker)
has(read("log/Z51Clock.log"), "CLOCK HIGH OK")
for n, arg in [("Parent", "parent"), ("Roll", "rollback")]:
    sp.run([sys.executable, "-c", git("show", rev + ":" + v.replace("verify-h49", "verify-stage")).decode(),
            arg, "33", p / f"log/Z51{n}.log"], check=True)
for n in ("network", "netlocks"):
    case(n, "network")
    has(read(n + "/report"), "STORED", "VALUE key", "abc")
for key in "listen accept socket_io sendmsg epoll_ctl epoll_wait retire".split():
    has(read("netlocks/serial"), "NET table free " + key)
for n, mode, key in [("life", "lifetime", "MAIN EXIT worker"), ("disk", "disk", "SQLITE_ELF_OK"),
                     ("reopen", "reopen", "rows=2000 commits=21 integrity=ok"), ("small", "speed", hashes[0]),
                     ("path", "path49", "PATH full residual=0")]:
    has(case("F51" + n + "synchronous", mode), key, release)
assert len({s.split()[0] for s in read("disks.sha256").splitlines()}) == 1
has(read("Before45"), "RACE old=0/0 new=1/66")
has(read("fullbuffered/serial"), "pages=496", "shutdown failed: -28")
has(case("F51Batchbuffered", "full"), "BATCH failed flush preserved tail",
    "BATCH retained prefix zero tail", "EXT2 ENOSPC recovered")
for m in ("synchronous", "journal", "buffered"):
    has(case("F51space" + m, "full"), "errno=28", "EXT2 ENOSPC recovered")
    has(case("F51big" + m, "speed"), hashes[1], "H44 integrity ok")
    has(case("F51write" + m, "write50"), "WRITE boundaries OK", release)
    log = case("F51pin45" + m, "race")
    assert log.index("PIN old") < log.index("REUSED fd=3") < log.index("RESUME old")
    has(log, "RACE old=1/65 new=1/66")
    for kind in ("FULL", "DATA"):
        name = "F51" + kind + m
        log = case(name, "fault")
        has(read(name + "/report"), "exit 65", "unclean after EIO")
        has(log, "IoError", "RETRY result=-1 errno=5", "shutdown failed: -5")
        if m == "synchronous":
            has(log, "PWRITE result=-1 errno=5", "CLOSE result=0")
        else:
            has(log, "PWRITE result=1", "SYNC result=-1 errno=5", "CLOSE result=-1 errno=5")
for n in ("inode", "flush"):
    has(case(n, "fault"), "IoError", "shutdown failed: -5")
for i, mode in enumerate(("close", "locks", "alias48"), 46):
    log = case(f"F51pin{i}buffered", mode)
    assert log.count("EXT2 final owner finished") == 1
    has(log, release)
for cpu in (0, 1):
    name = "trace" + str(cpu + 1)
    log = case(name, "write50")
    has(log, f"SMP enter tid=2 cpu={cpu}", "W50 used Flush status=0")
    assert log.index("W50 stage 0..6") < log.index("size=2") < log.index("EXT2 final owner finished")
    has(read(name + "/report"), "4162000054", "4e")
with tarfile.open(p / "media.tgz") as tar:
    media = {entry.name: hashlib.sha256(tar.extractfile(entry).read()).digest() for entry in tar}
assert len(media) == 27
for cut in ("CLEAN", "DIRTY"):
    for m in ("synchronous", "journal", "buffered", "defer", "until"):
        name = "F51" + cut + m
        has(case(name, "crash"), "CUT HERE")
        assert ("not clean" in read(name + "/state")) == (m == "until")
        assert (p / name / "journal").exists() == (cut == "DIRTY")
        db = sqlite3.connect((p / name / "main.db").as_uri() + "?immutable=1", uri=True)
        assert db.execute("select * from t").fetchall() == [(99 if cut == "DIRTY" and m != "buffered" else 42,)]
        db.close()
        if m == "until":
            has(case(cut + "-reject", "rejected -5"), "guest storage rejected: -5")
            assert media[f"Z51/{cut}-reject/test.raw"] == media[f"Z51/{name}/test.raw"] == media[f"Z51/{name}-back/test.raw"]
            has(read(name + "/repair.log"), "Pass 5")
        has(case(name + ("-repaired" if m == "until" else "-back"), "recover"), "RECOVER integrity OK", release)
has(case("isolation", "rejected -22"), "guest storage rejected: -22")
assert media["Z51/isolation/test.raw"] == media["Z51/F51CLEANsynchronous/test.raw"]
print("H4.9 PASS", rev, "matrix 16+3, boots 28, H4.1-4.4 20, EIO 6+2, recovery 8 direct + 2 offline")
