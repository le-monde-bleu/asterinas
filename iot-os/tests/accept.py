# SPDX-License-Identifier: MPL-2.0
"""Independently audit the P8-P10 matrix from archived sizes and UART logs."""
from itertools import product
from pathlib import Path
import re
import sys

if not __debug__:
    raise RuntimeError("assertions required")

expected = {}
for p, model, heap in product(("levels", "parity", "slice", "quantum3"),
                              ("inline", "worker"), ("dense", "heap-slab", "heap-pages")):
    features = {"actuator", p, heap, "heap-check"}
    if model == "worker":
        features.add("thread-events")
    expected[f"{p}-{model}-{heap}"] = features
for placement, heap in product(("first", "reverse", "best-fit", "worst-fit", "buddy"),
                               ("dense", "heap-slab")):
    features = {"gateway", "levels", "ring", heap, "heap-check"}
    if placement != "first":
        features.add(placement)
    expected[f"gateway-{placement}-{heap}"] = features
expected["monitor-worker"] = {"monitor", "thread-events", "wait-oldest", "dense", "heap-check"}
expected["monitor-inline"] = {"monitor", "levels", "dense", "heap-check"}

for arch in ("x86_64", "aarch64", "riscv64"):
    root = Path(sys.argv[1]) / arch / "composed"
    assert {p.stem for p in root.glob("*.uart")} == set(expected)
    rows = (root/"sizes.txt").read_text().splitlines()[1:]
    assert len(rows) == len(expected) == len({r.split()[0] for r in rows})
    assert "6 passed; 0 failed" in (root/"host.txt").read_text()
    report = (root/"run.txt").read_text()
    assert set(re.findall(r"^REJECT (\S+)", report, re.M)) == {
        "thread-events", "levels,exit-fifo", "best-fit,worst-fit",
        "reverse,worst-fit", "buddy,reverse", "dense,heap-pages"}
    spans = {}
    peaks = {}
    for row in rows:
        name, raw, text, data, bss, span, slack = row.split()
        f = set(raw.split(","))
        assert f == expected[name], (arch, name)
        assert int(span) + int(slack) == 3145728 and int(slack) >= 0
        assert re.search(r"^PASS " + re.escape(name) + r" peak ", report, re.M)
        log = (root/(name+".uart")).read_bytes()
        for mark in (b"IOT LIFE live=1 finalized=6 rollback=ok",
                     b"IOT ROUTE create=8 mismatch=reject tick=ok", b"IOT DONE"):
            assert log.count(mark) == 1, (name, mark)
        assert (b"IOT EXEC worker" in log) == ("thread-events" in f)
        assert (b"IOT REGISTRY replace=ok restore=ok" in log) == ("gateway" not in f)
        if f & {"levels", "parity", "wait-oldest"}:
            assert (b"IOT LEVELS tie=321" if "parity" in f else b"IOT LEVELS tie=312") in log
        else:
            assert re.search(rb"IOT SLICE requests=[1-9]", log)
        assert (b"IOT QUANTUM ticks=3" in log) == ("quantum3" in f)
        fields = dict(re.findall(rb"(\w+)=(\d+)", re.search(rb"IOT HEAP [ -~]+", log)[0]))
        assert fields[b"start"] == fields[b"end"]
        assert int(fields[b"alloc"]) == int(fields[b"free"]) >= 150
        spans[name] = int(span)
        peaks[name] = int(fields[b"peak"])
    print(arch, "36 boots, 6 rejected, max span", max(spans.values()),
          "min slack", 3145728-max(spans.values()))
    for heap in ("heap-pages", "heap-slab", "dense"):
        key = "levels-inline-" + heap
        print(key, "span", spans[key], "peak pages", peaks[key],
              "worker delta", spans["levels-worker-"+heap]-spans[key])
