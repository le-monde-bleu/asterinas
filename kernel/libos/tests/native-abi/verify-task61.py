# SPDX-License-Identifier: MPL-2.0
"""Check the H6.1 local run bundle. Use Python 3.9+ without -O."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import re
import subprocess as sp
import sys

if not __debug__:
    raise SystemExit("assertions are required")
parser = argparse.ArgumentParser()
parser.add_argument("bundle", type=Path)
parser.add_argument("repo", type=Path)
args = parser.parse_args()
root = args.bundle.resolve()


def read(name):
    return (root / name).read_text(encoding="utf8", errors="replace")


def git(*cmd):
    return sp.check_output(["git", "-C", args.repo, *cmd])


def evidence(name, *keys):
    s = read("logs/" + name)
    for key in keys:
        assert key in s, (name, key)
    assert "panicked" not in s and "unsupported syscall" not in s, name
    return s


manifest = json.loads(read("manifest.json"))
rev = manifest["revision"]
for path, digest in manifest["evidence"].items():
    assert hashlib.sha256((root / path).read_bytes()).hexdigest() == digest, path
sources = {f: h for h, f in (s.split() for s in read("source.sha256").splitlines())}
assert set(sources) == set(git("diff", "--name-only", "fb0a228d4", rev).decode().splitlines())
for path, digest in sources.items():
    assert hashlib.sha256(git("show", rev + ":" + path)).hexdigest() == digest, path
matrix = read("deps/results").splitlines()
assert len(matrix) == len(set(matrix)) == 17
for row in matrix:
    feature, result = row.split()
    tree = read("deps/" + feature + ".tree")
    assert result == "PASS" and "aster-task-abi " in tree and "aster-core " not in tree
    assert "Finished" in read("deps/" + feature + ".check")
for name, msg in [("ipc,network", "local IPC requires"), ("clock,sqlite", "clock must"),
                  ("sqlite-common", "requires a storage"), ("sqlite,sqlite-ext2", "single SQLite")]:
    assert msg in read("deps/reject-" + name + ".log")
evidence("unit.log", "3 passed")
status = {s.split()[0]: int(s.split()[-1].split("=")[1]) for s in read("logs/status").splitlines()}
release = "SMP released space=true threads=true"


def boot(label, *markers, tasks=None):
    name = "H61" + label
    assert status[name] == (65 if label == "Trap" else 33), name
    log = evidence(name + ".log", *markers, "HS EXIT 0" if label.startswith("K") else release)
    if tasks:
        starts, ends = [re.findall(r"SMP " + op + r" tid=(\d+) cpu=(\d+)", log)
                        for op in ("enter", "leave")]
        assert len(starts) == len(set(t for t, c in starts)) == tasks, (name, len(starts))
        assert Counter(starts) == Counter(ends), name
        assert log.count(release) == 1 and log.rindex("SMP leave") < log.index(release)
    return log


task = "TASK TLS=4 identities=4 shared-offset=ABCDE close=EBADF joined=3 OK"
clear = "CLEAR old=111 final=0 futex=0 OK"
for n, marker in [("task61", task), ("clear61", clear)]:
    evidence(n + ".linux", marker)
    boot("K" + n, marker)
boot("Kp9N", "SUITE OK")
boot("Kev55", "EV cancel OK")
boot("Kkernel55", "KI EINTR cleanup OK")
boot("Suite", "SUITE OK")
raw = [evidence("raw61b.linux"), boot("Kraw61b")]
for cpus in ("1", "4"):
    boot("Gtask61-" + cpus, task, tasks=4)
    boot("Gclear61-" + cpus, clear, tasks=2)
    raw.append(boot("RawB" + cpus, tasks=3))
    rejected = boot("Reject" + cpus, task, "TASK rollback 40 EFAULT", tasks=4)
    assert set(re.findall(r"SMP enter tid=(\d+)", rejected)) == {"1", "42", "43", "44"}
for s in raw:
    ids = re.findall(r"RAW flags=([37]d0f00) parent=(\d+) child=(\d+) clear=0 tls=private stack=private OK", s)
    assert [f for f, a, b in ids if a == b] == ["3d0f00", "7d0f00"] and ids[0][1] != ids[1][1]
for label, case, checker, tasks in [("Parent", "parent", "stage", 2), ("Roll", "rollback", "stage", 17),
                                    ("Normal", "normal", "smp", 2), ("Trap", "trap", "smp", 2)]:
    boot(label, tasks=tasks)
    name = "H61" + label
    script = git("show", rev + ":kernel/libos/tests/native-abi/verify-" + checker + ".py")
    sp.run([sys.executable, "-c", script.decode(), case, str(status[name]),
            root / "logs" / (name + ".log")], check=True)
boot("Limit", "THREAD LIMIT rounds=3 rejected=3 recovered=3 joined=99", tasks=100)
for name in ("Futex", "Select", "Sleep"):
    assert "GROUP ESCAPED" not in boot(name, "GROUP EXIT requested", tasks=2)
for n in ("trap", "normal"):
    evidence("joint" + n + ".out", "PASS joint " + n)
    log = evidence("joint" + n + ".serial", "DMA remapping enabled", "Interrupt remapping enabled")
    order = [log.index(k) for k in ("JOINT published", "JOINT exit", release, "JOINT detached",
                                    "JOINT drained discarded=1 segment=released", "JOINT followup bytes=4096 verified")]
    assert order == sorted(order)
evidence("ext.out", "PASS lifetime")
s = evidence("ext.serial", "MAIN EXIT worker memory=file=clock=ok", release)
assert s.count("EXT2 final owner finished") == 1 and s.index("EXT2 final owner finished") < s.index(release)
for name in ("mem1", "mem2", "workers"):
    evidence(name + ".out", "worker threads 4", "single OK", "disconnect OK",
             "slow reader + progress OK", "ordered pairs 256", "PASS mem")
threads = re.findall(r"SMP sendmsg tid=(\d+) cpu=(\d+)", evidence("workers.serial"))
assert len(set(t for t, c in threads)) == 4 and {c for t, c in threads} == {"0", "1"}
print("H6.1 local PASS", rev, len(sources), "files, 17+4 builds, senders", threads)
