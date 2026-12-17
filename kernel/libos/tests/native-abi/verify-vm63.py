# SPDX-License-Identifier: MPL-2.0
"""Offline verification for the H6.3 comp-research evidence bundle."""
import hashlib
import json
from collections import Counter
from pathlib import Path
import re
import subprocess as sp
import sys

if not __debug__:
    raise SystemExit("Run without -O")
root, repo = map(Path, sys.argv[1:])


def read(name):
    return (root / name).read_text(encoding="utf8", errors="replace")


def git(*args):
    return sp.check_output(["git", "-C", repo, *args])


def check(name, *markers):
    s = read("logs/" + name)
    for marker in markers:
        assert marker in s, (name, marker)
    assert not any(m in s for m in ("panicked", "unsupported syscall", "VM FAIL", "CUT FAIL", "EDGE FAIL", "CUT escaped", "EDGE escaped", "RACE FAIL")), name
    return s


manifest = json.loads(read("manifest.json"))
rev = manifest["revision"]
for path, digest in manifest["evidence"].items():
    assert hashlib.sha256((root / path).read_bytes()).hexdigest() == digest, path
sources = {f: h for h, f in (s.split() for s in read("source.sha256").splitlines())}
assert set(sources) == set(git("diff", "--name-only", manifest["parent"], rev).decode().splitlines())
for path, digest in sources.items():
    assert hashlib.sha256(git("show", rev + ":" + path)).hexdigest() == digest, path
assert Path(__file__).read_bytes() == git("show", rev + ":kernel/libos/tests/native-abi/verify-vm63.py")
matrix = read("deps/results").splitlines()
assert len(matrix) == len(set(matrix)) == 17
for row in matrix:
    feature, result = row.split()
    tree = read("deps/" + feature + ".tree")
    assert result == "PASS" and "aster-vm-abi " in tree and "aster-core " not in tree
    assert "Finished" in read("deps/" + feature + ".check")
for name, msg in [("ipc,network", "local IPC requires"), ("clock,sqlite", "clock must"),
                  ("sqlite-common", "requires a storage"), ("sqlite,sqlite-ext2", "single SQLite")]:
    assert msg in read("deps/reject-" + name + ".log")
check("unit.log", "4 passed")
status = {s.split()[0]: int(s.split()[3].split("=")[1]) for s in read("logs/status").splitlines()}
release = "SMP released space=true threads=true"


def boot(label, *markers, tasks=None):
    name = "H63" + label
    assert status[name] == (65 if label.startswith(("Trap", "Cut")) else 33), name
    log = check(name + ".log", *markers, "HS EXIT 0" if label.startswith("K") else release)
    if tasks:
        starts, ends = [re.findall(r"SMP " + op + r" tid=(\d+) cpu=(\d+)", log)
                        for op in ("enter", "leave")]
        assert len(starts) == len(set(t for t, c in starts)) == tasks, (name, len(starts))
        assert Counter(starts) == Counter(ends), name
        assert log.count(release) == 1 and log.rindex("SMP leave") < log.index(release)
    return log


common = ["VM anon protect hole brk OK", "VM private offset OK", "VM ceiling OK",
          "VM alias peer=32 OK", "VM sync partial truncate reuse OK"]
check("final.linux", *common)
boot("Kfinal", *common)
boot("Kp9", "SUITE OK")
boot("GF1", "SUITE OK")
boot("Small", "STREAM partial busy release grow zero OK")
for c in ["1", "4"]:
    boot("SF" + c, *common, tasks=2)
    boot("EF" + c, "ROLLBACK image=16 stack=16 spaces=released",
         "EDGE rollback anon=3 shared=3 OK", "EDGE writeback EIO retry=37 partial EOF OK",
         "EDGE futex reuse residual=0 OK", tasks=2)
    boot("RF" + c, "RACE pairs=24", "residual=0 OK", tasks=49)
    for label, marker in [("Trap", "EDGE protected survivor=77 OK"),
                          ("Cut", "CUT survivor prefix=17 replacement=42 OK")]:
        order = ["user task 2 stopped with UserException", marker, release, "SMP worker failure observed"]
        if label == "Cut":
            order.insert(0, "CUT aliases=2 revoked regrow=zero")
        log = boot(label + c, *order, tasks=2)
        assert log.count("UserException") == 1
        positions = [log.index(m) for m in order]
        assert positions == sorted(positions)
for label, marker, mode in [("ExtF", "VM ext private OK", "mapping63"),
                            ("SpeedF", "H44 integrity ok", "speed")]:
    check(label + ".out", "exit 33", "PASS " + mode)
    log = check(label + ".serial", "DMA remapping enabled", "Interrupt remapping enabled",
                marker, "EXT2 final owner finished", release)
    assert log.count("EXT2 final owner finished") == 1
    assert log.index(marker) < log.index("EXT2 final owner finished") < log.index(release)
check("mem.out", "worker threads 4", "single OK", "disconnect OK", "slow reader + progress OK",
      "ordered pairs 256", "PASS mem")
hashes = {s.split()[1]: s.split()[0] for s in read("images.sha256").splitlines()}
assert hashes["H63final"] == hashes["H63SF/guest/memcached"]
assert "aster-open-file " not in read("deps/clock.tree")
assert "aster-open-file " in read("deps/sqlite.tree")
print("H6.3 local PASS", rev, len(sources), "files, 17+4 builds")
