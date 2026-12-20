# SPDX-License-Identifier: MPL-2.0
"""Pair identical P10/P11 vectors, preserving missing measurements as NA."""
import csv
from pathlib import Path
import re
import sys

if not __debug__:
    raise SystemExit("run without -O")


def rows(path):
    for line in path.read_text().splitlines()[1:]:
        yield line.split()


def images(root):
    spans = {}
    table = {}
    for key, span, stacks, heap, limit, slack in rows(root / "pre/budget.txt"):
        assert (int(stacks), int(heap), int(limit)) == (4194304, 1048576, 8388608)
        spans[key] = int(span)
    for folder in ("pre", "matrix", "matrix/whole"):
        for key, text, data, bss, boot in rows(root / folder / "sizes.txt"):
            table[key] = ("", int(text), int(data), int(bss), spans.get(key), int(boot))
    for key, flags, text, data, bss, span, slack in rows(root / "composed/sizes.txt"):
        table[key] = (flags, int(text), int(data), int(bss), int(span), None)
    for line in (root / "regression.txt").read_text().splitlines():
        if re.fullmatch(r"(fifo|priority)-udp \d+ \d+ \d+", line):
            key, text, data, bss = line.split()
            table[key] = ("", int(text), int(data), int(bss), None, None)
    assert len(table) == 73, (root, len(table))
    return table


def peaks(root):
    files = list(root.rglob("*.uart"))
    assert len(files) == 79, len(files)
    result = {}
    for path in files:
        data = path.read_bytes()
        assert b"IOT DONE" in data
        match = re.search(rb"IOT HEAP [ -~]+?peak=(\d+)", data)
        if match:
            result[str(path.relative_to(root))] = int(match[1])
    return result


old, new = map(Path, sys.argv[1:3])
baseline, revision = sys.argv[3:] or ("P10", "P11")
columns = ["text", "data", "bss", "span", "boot"]
with (new / "delta.csv").open("w", newline="") as out:
    w = csv.writer(out, lineterminator="\n")
    w.writerow(
        ["arch", "image"] + [x + "_" + y for x in (baseline, revision, "delta") for y in columns]
    )
    for arch in ("x86_64", "aarch64", "riscv64"):
        left, right = [images(root / arch) for root in (old, new)]
        assert left.keys() == right.keys()
        changes = []
        for key, (flags, *a) in sorted(left.items()):
            other, *b = right[key]
            assert flags == other
            delta = [None if x is None else y - x for x, y in zip(a, b)]
            w.writerow([arch, key, *a, *b, *delta])
            changes.append(delta)
        print(arch, f"73 paired images, {revision} minus {baseline} (bytes)")
        for name, series in zip(columns, zip(*changes)):
            valid = [x for x in series if x is not None]
            print(name, len(valid), "min", min(valid), "max", max(valid), "equal", valid.count(0))
        p, q = [peaks(root / arch) for root in (old, new)]
        assert p.keys() == q.keys()
        peaks_delta = [q[k] - p[k] for k in p]
        print(
            "heap peak pages",
            len(p),
            "min",
            min(peaks_delta),
            "max",
            max(peaks_delta),
            "equal",
            peaks_delta.count(0),
        )
        for filename in ("layout.txt", "boundary.txt", "boot.lock"):
            assert (old / arch / "pre" / filename).read_text() == (
                new / arch / "pre" / filename
            ).read_text(), filename
        print("same layout, boundary results and boot.lock")
        if revision != "P11":
            continue
        pairs = list(rows(new / arch / "paired.txt"))
        assert len(pairs) == 8
        for (a, key, *before), (b, k, *after) in zip(pairs[:4], pairs[4:]):
            assert a == "p10" and b == "p11" and k == key
            print("same-path", key, *(int(y) - int(x) for x, y in zip(before, after)))
