# SPDX-License-Identifier: MPL-2.0
"""Offline verification for the H6.2 comp-research evidence bundle."""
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
    assert not any(m in s for m in ("panicked", "unsupported syscall", "SYNC FAIL", "RACE FAIL")), name
    return s


manifest = json.loads(read("manifest.json"))
rev = manifest["revision"]
for path, digest in manifest["evidence"].items():
    assert hashlib.sha256((root / path).read_bytes()).hexdigest() == digest, path
sources = {f: h for h, f in (s.split() for s in read("source.sha256").splitlines())}
assert set(sources) == set(git("diff", "--name-only", manifest["parent"], rev).decode().splitlines())
for path, digest in sources.items():
    assert hashlib.sha256(git("show", rev + ":" + path)).hexdigest() == digest, path
assert Path(__file__).read_bytes() == git("show", rev + ":kernel/libos/tests/native-abi/verify-sync62.py")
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
check("unit.log", "6 passed")
status = {s.split()[0]: int(s.split()[3].split("=")[1]) for s in read("logs/status").splitlines()}
release = "SMP released space=true threads=true"


def boot(label, *markers, tasks=None):
    name = "H62" + label
    assert status[name] == (65 if label == "Trap" else 33), name
    log = check(name + ".log", *markers, "HS EXIT 0" if label.startswith("K") else release)
    if tasks:
        starts, ends = [re.findall(r"SMP " + op + r" tid=(\d+) cpu=(\d+)", log)
                        for op in ("enter", "leave")]
        assert len(starts) == len(set(t for t, c in starts)) == tasks, (name, len(starts))
        assert Counter(starts) == Counter(ends), name
        assert log.count(release) == 1 and log.rindex("SMP leave") < log.index(release)
    return log


sync = ["SYNC params timeout OK", *(f"SYNC mode={i} OK" for i in range(6)), "SYNC OK"]
check("signal.linux", *sync)
boot("KFsignal62", *sync)
boot("KFp9N", "SUITE OK")
boot("GF1", "SUITE OK")
clear = "CLEAR old=111 final=0 futex=0 OK"
boot("KFclear61", clear)
races = [check("racef.linux"), boot("KFrace62f")]
for c in ["1", "4"]:
    boot("Targets" + c, "TARGET holes=40 OK", "TARGET epoll=EINTR stale=ESRCH OK", tasks=2)
    boot("TF" + c, *sync, tasks=7)
    boot("CF" + c, clear)
    races.append(boot("RF" + c, tasks=49))
for log in races:
    match = re.search(r"RACE pairs=24 wake=(\d+) cancel=(\d+) residual=0 OK", log)
    assert match and sum(map(int, match.groups())) == 24 and int(match[2]) >= 16
# Preserve the exploratory counterexample. Its clear-TID observation preceded
# leader CPU unbind, so it is not evidence for the stronger ordering.
marker = "MAIN EXIT worker memory=file=clock=ok"
early = boot("Parent", marker, tasks=2)
assert early.index(marker) < early.index("SMP leave tid=1 cpu=0")
for c in ("1", "4"):
    log = boot("Retired" + c, "PARENT clear=0 target=ESRCH", marker, tasks=2)
    assert log.index("PARENT clear=0") < log.index(marker) < log.index("SMP leave tid=2")
parents = [("PF" + str(i), "parent", "stage", 2) for i in range(1, 5)]
for label, case, checker, tasks in [*parents, ("Roll", "rollback", "stage", 17),
                                    ("Trap", "trap", "smp", 2)]:
    boot(label, tasks=tasks)
    name = "H62" + label
    script = git("show", rev + ":kernel/libos/tests/native-abi/verify-" + checker + ".py")
    sp.run([sys.executable, "-c", script.decode(), case, str(status[name]),
            root / "logs" / (name + ".log")], check=True)
for name in ("Futex", "Select", "Sleep", "FF"):
    assert "GROUP ESCAPED" not in boot(name, "GROUP EXIT requested", tasks=2)
for name in ("mem1b", "mem2", "workers", "finalmem"):
    check(name + ".out", "worker threads 4", "single OK", "disconnect OK",
          "slow reader + progress OK", "ordered pairs 256", "PASS mem")
threads = re.findall(r"SMP sendmsg tid=(\d+) cpu=(\d+)", check("workers.serial"))
assert len(set(t for t, c in threads)) == 4 and {c for t, c in threads} == {"0", "1"}
print("H6.2 local PASS", rev, len(sources), "files, 17+4 builds")
