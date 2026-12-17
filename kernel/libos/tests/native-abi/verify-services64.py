# SPDX-License-Identifier: MPL-2.0
"""Verify a saved native service run. Report every large Redis trial separately."""
from pathlib import Path
import csv
import hashlib
import json
import re
import subprocess as sp
import sys

if not __debug__:
    raise SystemExit("assertions required")
root, repo = map(Path, sys.argv[1:])


def read(name):
    return (root / name).read_text(errors="replace", encoding="utf8")


def git(*args):
    return sp.check_output(["git", "-C", repo, *args])


def digest(data):
    return hashlib.sha256(data).hexdigest()


m = json.loads(read("manifest.json"))
for path, sha in m["files"].items():
    assert digest((root / path).read_bytes()) == sha, path
rev = m["revision"]
files = {path: h for h, path in (s.split() for s in read("source.sha256").splitlines())}
assert set(git("diff", "--name-only", m["base"], rev).decode().splitlines()) == set(files)
for path, sha in files.items():
    assert digest(git("show", rev + ":" + path)) == sha, path
images = {path: h for h, path in (s.split() for s in read("images.sha256").splitlines())}
for code, app in [("R", "redis"), ("N", "nginx"), ("S", "sqlite-speedtest")]:
    guest = "H64F" + code
    deps = read("deps/" + guest + ".txt")
    assert "aster-core " not in deps and "aster-vm-abi " in deps and "aster-task-abi " in deps
    assert ("aster-open-file " in deps) == (code != "R")
    elf = images["H64/" + app + ".elf"]
    assert images[guest + "/guest/memcached"] == elf
    assert elf in read("logs/FL" + code + ".out")
    assert images[guest + "i.iso"] in read("logs/FG" + code + ".out")
    for platform in ("FL", "FG"):
        result = read("logs/" + platform + code + ".out")
        assert "PASS " + app in result
        if code != "S":
            assert "negative path verified" in result and "post-load content verified" in result
        if code == "R":
            assert "redis shutdown verified" in result
for label, count in [("FGN", 1000), ("FGNkeep", 1000), ("FGN10", 10000)]:
    text = read("logs/" + label + ".out")
    assert "PASS nginx" in text and "Non-2xx responses:" not in text
    for field, value in [("Complete requests", count), ("Failed requests", 0),
                         ("HTML transferred", count*32768)]:
        assert re.search(rf"^{field}:\s+{value}(?: bytes)?\s*$", text, re.M)
    if label == "FGNkeep":
        assert re.search(r"Keep-Alive requests:\s+1000\b", text)
for label in ("FLS", "FGS", "H64KS2"):
    text = read("logs/" + label + ".serial")
    assert "SQLITE_BENCH_BEGIN 1 65536 " in text and "SQLITE_BENCH_END 0 " in text
    assert "Verification Hash: 111130 1e792c9db61996c477b8ab5ce2d690052e8dae74824a430a" in text
assert "HS EXIT 0" in read("logs/H64KS2.serial")
assert images["H64/root/bin/sqlite-txn"] == images["H64/sqlite-speedtest.elf"]
assert "SUITE OK" in read("logs/H64Core.serial") and "PASS mem" in read("logs/mem.out")
for label in ("GR10", "FGR10", "FGR10r2", "FGR10r3"):
    text = read("logs/" + label + ".out")
    if "PASS redis" not in text:
        print(label, "INCOMPLETE", text.splitlines()[-1][:140])
        continue
    rows = [r for r in csv.reader(text.splitlines()) if r and r[0] in ("SET", "GET")]
    assert [r[0] for r in rows] == ["SET", "GET"]
    assert "redis shutdown verified" in text and "SMP released space=true threads=true" in read("logs/" + label + ".serial")
    print(label, "SET/GET", [r[1] for r in rows])
print("Verified native application smoke tests", rev, len(files), "files")
