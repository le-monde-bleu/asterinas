# SPDX-License-Identifier: MPL-2.0
"""Compare two completed platforms or two revisions of one platform (target directories or archives)."""
import csv
from pathlib import Path
import re
import sys

if not __debug__:
    raise RuntimeError("run without -O")
x, peer = map(Path, sys.argv[1:3])
label = sys.argv[3] if len(sys.argv) > 3 else "x86"


def tables(root, file):
    return {n: tuple(map(int, vals)) for n, *vals in (
        s.split() for s in (root / file).read_text().splitlines()[1:])}


def marks(path):
    lines = re.findall(rb"IOT [ -~]+", path.read_bytes())
    assert lines[-1] == b"IOT DONE", path
    for s in lines:
        if s.startswith(b"IOT IRQ "):
            yield s.split()[-1]
        elif s.startswith(b"IOT HEAP "):
            yield tuple(t for t in s.split() if t.split(b"=")[0] in
                        (b"max", b"spread", b"cache", b"alloc", b"free", b"slab"))
        elif s.startswith((b"IOT SLICE ", b"IOT SAMPLE ", b"IOT EVENT ")):
            yield s.split()[1]
        else:
            yield s


def inventory(root):
    with (root / "pre/trusted.tsv").open() as f:
        return {line["package"]+"@"+line["version"] for line in csv.DictReader(f, delimiter="\t")}


def results(path):
    with path.open() as f:
        rows = list(csv.DictReader(f))
    assert sorted(int(r["id"]) for r in rows) == list(range(2, 650))
    # The request payload is a pure function of id and kind in mixed.py.
    return {(r["phase"], r["wave"], r["id"], r["kind"]): r["status"] for r in rows}


def frames(path):
    lines = [line.split() for line in path.read_text().splitlines()]
    assert len(lines) >= 145
    # P3 may retry sequence 1 during ARP resolution. Each duplicate has
    # already been validated against the original response by udp.py.
    while len(lines) > 145 and lines[0] == lines[1]:
        lines.pop(0)
    assert len(lines) == 145
    return lines


for path in ("pre", "matrix", "matrix/whole"):
    left, right = (tables(r / path, "sizes.txt") for r in (x, peer))
    assert left.keys() == right.keys()
    print(path, f"image {label}_text data bss peer_text data bss")
    for name, values in left.items():
        print(name, *values[:3], *right[name][:3])
assert len(tables(x/"pre", "sizes.txt")) == 26
for f in ("layout.txt", "boundary.txt"):
    assert (x/"pre"/f).read_text() == (peer/"pre"/f).read_text(), f
for root in (x, peer):
    assert len(tables(root/"pre", "budget.txt")) == 26
    assert len(list((root/"pre").glob("*.uart"))) == 28
for p in sorted((x/"pre").glob("*.uart")):
    a, b = list(marks(p)), list(marks(peer/"pre"/p.name))
    assert a == b, (p.name, a, b)
print("MATCH 28 serial boots and P2 host boundary results")
for n in ("fifo-udp", "priority-udp"):
    a, b = (frames(root/"net"/(n+".frames")) for root in (x, peer))
    assert [q for q, r in a] == [q for q, r in b]
    print("UDP", n, "requests", len(a), "different replies", sum(i != j for i, j in zip(a, b)))
for root in (x, peer):
    assert len(list((root/"matrix").rglob("*.csv"))) == 13
for p in sorted((x/"matrix").rglob("*.csv")):
    path = p.relative_to(x)
    a, b = results(p), results(peer/path)
    assert a.keys() == b.keys()
    changes = [k for k in a if a[k] != b[k]]
    assert all(k[0] == "burst" for k in changes)
    print("MIX", path.as_posix(), "status changes", len(changes), "of", len(a))
a, b = inventory(x), inventory(peer)
print("Review closure", label, len(a), "peer", len(b), "common", len(a & b))
print(label, "only", *sorted(a-b))
print("peer only", *sorted(b-a))
