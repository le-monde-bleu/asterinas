# SPDX-License-Identifier: MPL-2.0
"""Recompute all phase statistics from host timestamps and guest counters."""
import csv
from math import ceil
from pathlib import Path
import re
import sys

folder = Path(sys.argv[1])


def q(vals, p):
    return sorted(vals)[ceil(p*len(vals))-1] if vals else "-"


def stats(name):
    with (folder / (name+".csv")).open() as f:
        rows = list(csv.DictReader(f))
    assert sorted(int(r["id"]) for r in rows) == list(range(2, 650))
    log = (folder / (name+".uart")).read_bytes().decode(errors="replace")
    assert "IOT DONE" in log
    info = re.search(r"IOT MIX workers=(\d+) reserved=(\w+) segmented=(\w+) bytes=(\d+) job=(\d+)", log)
    policy, n, variant = name.split("-")
    assert "IOT INIT policy="+policy in log
    assert info.group(1, 2, 3) == (n, str(variant == "reserved").lower(), str(variant != "whole").lower())
    mem = re.search(r"IOT BATCH peak=(\d+) busy=(\d+) stale=1 invalid=(\d+) base=(\d+) end=(\d+) high=(\d+)", log)
    peak, busy, invalid, base, end, high = map(int, mem.groups())
    assert peak == 8 and busy == sum(r["status"] == "2" for r in rows)
    jobs = list(map(int, re.findall(r"IOT JOBS (\d+)", log)))
    assert len(jobs) == int(n) and sum(jobs) == 649-busy
    m = re.search(r"IOT LAG max=(\d+) missed=(\d+) hist=\[([0-9, ]+)\]", log)
    samples = [i for i, count in enumerate(map(int, m[3].split(","))) for _ in range(count)]
    assert samples
    print("RESOURCE", name, "queue_B", info[4], "peak_jobs", peak, "job_B", info[5],
          "heap_pages_start_end_peak", base, end, high, "workers", *jobs)
    print("SAMPLE", name, "n", len(samples), "missed", m[2], "p50_p99_max_ticks",
          q(samples, .5), q(samples, .99), m[1])
    for phase, total in (("idle", 100), ("mixed", 400), ("burst", 144), ("recover", 4)):
        data = [r for r in rows if r["phase"] == phase]
        assert len(data) == total
        duration = (max(int(r["recv_ns"]) for r in data)-min(int(r["sent_ns"]) for r in data))/1e9
        for kind, label in (("4", "control"), ("3", "report")):
            group = [r for r in data if r["kind"] == kind]
            if not group:
                continue
            good = [r for r in group if r["status"] == "0"]
            refused = sum(r["status"] == "2" for r in group)
            timeout = sum(r["status"] == "timeout" for r in group)
            assert len(good)+refused+timeout == len(group)
            assert not timeout and (phase == "burst" or not refused)
            latency = [round((int(r["recv_ns"])-int(r["sent_ns"]))/1e6, 3) for r in good]
            ticks = [int(r["wait_ticks"]) for r in good]
            print(name, phase, label, len(group), len(good), refused, timeout,
                  round(len(good)/duration, 2), q(latency, .5), q(latency, .99),
                  max(latency, default="-"), q(ticks, .99))


print("image phase kind offered ok busy timeout ok_per_sec rtt50_ms rtt99_ms max_ms wait99_ticks")
for row in (folder / "sizes.txt").read_text().splitlines()[1:]:
    stats(row.split()[0])
