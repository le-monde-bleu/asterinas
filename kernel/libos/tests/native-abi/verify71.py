# SPDX-License-Identifier: MPL-2.0
"""Verify the archived H7-02 run, including symbol checks and negative controls."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import re
import subprocess

p = argparse.ArgumentParser()
p.add_argument("root", type=Path)
p.add_argument("repo", type=Path)
p.add_argument("--export", action="store_true")
a = p.parse_args()
if not __debug__:
    p.error("assertions required")


def read(name):
    return (a.root / name).read_text(encoding="utf8", errors="replace")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def table(name):
    return {f: h for h, f in map(str.split, read(name).splitlines())}


for f, expected in table("source.sha256").items():
    data = subprocess.check_output(["git", "-C", a.repo, "show", "889f4e5fd:" + f])
    assert digest(data.replace(b"\r\n", b"\n")) == expected, f
images = table("images.sha256")
status = {line.split()[0]: int(line.split()[3][3:]) for line in read("logs/status").splitlines()}
counts = {k: int(v) for k, v in map(str.split, read("markers").splitlines())}
cases = []
for name, expected in counts.items():
    lines = read("deps/" + name + ".hits").splitlines()
    assert len(lines) == expected and all("::H71_HITS" in line for line in lines), name
assert images["H71/Dirty/test.raw"] == images["H71/Refuse/test.raw"]
assert images["H71/repaired.raw"] == images["H71/Deny/test.raw"]
for app, image in [("E", "E"), ("Wd", "Wd"), ("Refuse", "R"), ("Recover", "R"),
                   ("Dirty", "Dirty"), ("Deny", "Deny"), ("Unflush", "Fault"),
                   ("Undata", "Fault"), ("Uninode", "Fault")]:
    assert images["H71" + image + ".iso"] in read("H71/" + app + ".out")
release = "SMP released space=true threads=true"


def record(name, goal, path):
    cases.append([name, goal, path, "PASS"])


def boot(name, *markers, trace=False):
    path = "logs/" + name + ".log"
    s = read(path)
    assert status[name] == 33 and "panic" not in s.lower(), name
    assert all(m in s for m in markers) and "HIT FAIL" not in s, name
    assert ("H71 G " in s or "H71 K " in s) == trace, name
    record(name, " + ".join(markers), path)
    return s


plain = "I Q DMA E Wd Exit Multi Joint Several C R Fault G T P Control".split()
for name in plain:
    assert counts["H71" + name] == 0, name
    assert "aster-core " not in read("deps/H71" + name + ".tree")
assert counts["H71K"] == counts["H71Trace"] == 9
assert counts["H70Kfull"] == 0
assert len({images[f] for f in ("H71dual", "H71Control/guest/memcached",
                              "H71Trace/guest/memcached", "H71dualroot/bin/sqlite-txn")}) == 1
assert images["H71timer"] == images["H71timerroot/bin/sqlite-txn"]
assert "HIT done" in read("H71/dual.linux")
assert "TIMER delivered=3 OK" in read("H71/timer.linux")
boot("H71I", "EV timeout duplicate wake select OK", "EV cancel OK", release)
boot("H71Q", "SUITE OK", "LIMIT OK", release)
boot("H71DMA", "DMA remapping enabled", "DMA OK remaps=32 invalid_ranges=64", "CLOCK OK", release)
boot("H70KfullH71dual", "HIT done", "HS EXIT 0")
boot("H70KfullH71timer", "TIMER delivered=3 OK", "HS EXIT 0")
boot("H71Control", "HIT done", release)


def snapshots(name, side, prefix, end):
    text = boot(name, prefix + " begin", end, "HS EXIT 0" if side == "K" else release, trace=True)
    section = text.split(prefix + " begin", 1)[1].split(end, 1)[0]
    return [{k: int(v) for k, v in re.findall(r"([a-z-]+)=(\d+)", line)}
            for line in section.splitlines() if "H71 " + side + " " in line]


k0, k1 = snapshots("H71KH71dual", "K", "HIT", "HIT done")
g0, g1 = snapshots("H71Trace", "G", "HIT", "HIT done")
timer = snapshots("H71KH71timer", "K", "TIMER", "TIMER delivered=3 OK")
assert len(timer) == 4 and all(b["work-state"] > x["work-state"] for x, b in zip(timer, timer[1:]))
assert len(k0) == 9 and k0.keys() == k1.keys() == g0.keys() == g1.keys()
hits = []
for key in sorted(k0):
    delta = k1[key] - k0[key]
    extra = timer[-1][key] - timer[0][key]
    assert (delta > 0 or (key == "work-state" and extra > 0)) and g1[key] > g0[key], key
    hits.append([key, delta, g1[key] - g0[key], extra])


def check(case, marker, *serial):
    path = f"H71/{case}.out"
    assert marker in read(path), case
    s = read(f"H71/{case}/serial")
    assert "panic" not in s.lower() and all(m in s for m in serial), case
    record(case, marker, path)
    return s


check("E", "PASS mapping63", "VM ext private OK", release)
s = check("Wd", "PASS withdraw", "BIO drained withdrawn=32 delivered=32 segments_released=64", release)
assert s.count("EXT2 final owner finished") == 1 and s.count("PROBE commit us=") == 21
for case, mode in [("Tsingle", "trap"), ("Joint", "normal")]:
    s = check(case, "PASS joint " + mode, release)
    order = ["JOINT exit tid=2 pending=1 owner=dropped", release,
             "JOINT detached pending=1 segment=live", "JOINT drained discarded=1 segment=released",
             "JOINT followup bytes=4096 verified"]
    offsets = [s.index(m) for m in order]
    assert offsets == sorted(offsets) and s.count("JOINT drained") == 1
for case, order in [("T0123", "0123"), ("T3210", "3210"), ("T2031", "2031"), ("Several", "2031")]:
    mode = "normal" if case == "Several" else "trap"
    s = check(case, "PASS multi " + mode + " " + order, release,
              "MULTI survivor clock=ok masks=3,3 tids=clear")
    assert s.count("MULTI ack") == 4
    for i in range(4):
        disposition = "discarded" if i < 2 else "delivered"
        assert s.count(f"MULTI ack id={i} {disposition} released") == 1
    for phase in ("irq", "complete"):
        assert [int(x) for x in re.findall("ORDER " + phase + r" byte=(\d+)", s)] == [
            (8 + int(x)) << 20 for x in order]
for fail in ("data", "inode", "flush"):
    s = check("Un" + fail, "PASS fault", "WRITEBACK error OK", "SQLite ext2 shutdown failed: -5")
    assert "EXT2 final owner finished" not in s and "RETRY result=-1 errno=5" in s
check("Dirty", "PASS crash", "COMMIT 42", "UNCOMMITTED 99", "CUT HERE")
assert "not clean" in read("H71/dirty-state")
for name, code in [("Refuse", "-5"), ("Deny", "-22")]:
    s = check(name, "PASS rejected " + code, "guest storage rejected: " + code)
    assert "TASK begin" not in s and "EXT2 final owner" not in s
check("Recover", "PASS recover", "RECOVER integrity OK", "EXT2 final owner finished")
for app in ("T", "G"):
    path = "H71/" + app + "/summary.json"
    summary = json.loads(read(path))
    assert summary["image_sha256"] == images["H71" + app + ".iso"]
    if app == "T":
        assert summary["full"]["write_failure"]["body"] == "object storage failed"
        for key in ("first", "second"):
            assert summary["normal"][key]["jpeg_sha256"] == summary["reference_sha256"]
    else:
        samples = summary["samples"]
        assert [item["size"] for item in samples] == [10, 10000, 100000, 10]
        assert samples[0]["result_md5"] == samples[-1]["result_md5"]
    record(app, "HTTP verification", path)
for sample, modes in [("P2", ["tcp", "udp-rx", "udp-tx"]), ("limited", ["udp-rx", "udp-tx"])]:
    path = "H71/" + sample + ".out"
    for mode in modes:
        row, = [json.loads(line.split(" ", 2)[2]) for line in read(path).splitlines()
                if line.startswith(mode + " sum_received ")]
        assert row["bytes"] > 0 and 9.5 <= row["seconds"] <= 15
        print(sample, mode, row.get("lost_percent"))
        record(sample + "-" + mode, "transfer only", path)
for name, header, rows in [("cases.csv", ["case", "expected", "evidence", "result"], cases),
                           ("hits.csv", ["component", "K_delta", "G_delta", "K_timer_delta"], hits)]:
    if a.export:
        with (a.root / name).open("w", newline="", encoding="utf8") as f:
            csv.writer(f).writerows([header, *rows])
    else:
        assert list(csv.reader(read(name).splitlines())) == [header, *[list(map(str, row)) for row in rows]]
print("H7-02 PASS", len(cases), "checks", len(hits), "shared components")
