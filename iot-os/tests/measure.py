# SPDX-License-Identifier: MPL-2.0
"""Compare check.sh outputs or the two archived result directories."""
import re
import sys
import tarfile
from pathlib import Path


def sizes(folder):
    def rows(file):
        return {name: list(map(int, values)) for name, *values in
                map(str.split, (folder / file).read_text().splitlines()[1:])}

    sections, budget = rows("sizes.txt"), rows("budget.txt")
    if sections.keys() != budget.keys():
        raise ValueError("incomplete budget")
    for name, (span, stack, heap, limit, slack) in budget.items():
        if (stack, heap, limit) != (4194304, 1048576, 8388608) or span + stack + heap + slack != limit:
            raise ValueError(name)
        sections[name].extend((span, slack))
    return sections


def logs(folder):
    def parse(data):
        lines = re.findall(rb"IOT [ -~]+", data)
        if not lines or lines[-1] != b"IOT DONE":
            raise ValueError("incomplete serial log")
        return lines

    if (folder / "serial.tar.gz").is_file():
        with tarfile.open(folder / "serial.tar.gz") as archive:
            return {p.name: parse(archive.extractfile(p).read()) for p in archive
                    if p.name.endswith(".uart")}
    return {p.name: parse(p.read_bytes()) for p in folder.glob("*.uart")}


def comparable(lines):
    for line in lines:
        if line.startswith(b"IOT PLACEMENT "):
            continue
        if line.startswith(b"IOT IRQ "):
            yield line.split()[-1]
        else:
            yield re.sub(rb"^IOT (EVENT|SAMPLE|SLICE requests=).*", rb"IOT \1", line)


control, assembled = map(Path, sys.argv[1:])
for filename in ("trusted.tsv", "boot.lock"):
    if (control / filename).read_text() != (assembled / filename).read_text():
        raise ValueError(f"changed {filename}")
before, after = sizes(control), sizes(assembled)
variants = {
    "priority-base-exit": "priority-base",
    "priority-base-passive": "priority-base",
    "fifo-base-counted": "fifo-base",
    "fifo-gateway-reverse": "fifo-gateway",
    "priority-gateway-combined": "priority-gateway",
}
if len(before) in (16, 19):
    variants = {}
if "fifo-base-ring" in after and len(before) < 19:
    variants.update({"fifo-base-ring": "fifo-base", "priority-base-ring": "priority-base",
                     "priority-gateway-ring": "priority-gateway"})
if "fifo-base-slab" in after:
    variants.update({f"fifo-base-{name}": "fifo-base" for name in
                     ("pages", "slab", "cache", "spread", "small", "plain")})
    variants["priority-gateway-heap"] = "priority-gateway-ring"
if len(before) not in (11, 16, 19) or set(after) != set(before) | set(variants):
    raise ValueError("unexpected image set")
print("image reference text data bss iso span slack")
for name, values in after.items():
    ref = variants.get(name)
    base = after[ref] if ref else before[name]
    print(name, ref or "control", *(a-b for a, b in zip(values, base, strict=True)))

old, new = logs(control), logs(assembled)
if len(old) != len(before) + 2 or new.keys() != old.keys() | {n + ".uart" for n in variants}:
    raise ValueError("unexpected boot set")
for name in sorted(old):
    if list(comparable(old[name])) != list(comparable(new[name])):
        raise ValueError(f"functional markers differ in {name}")
    print("MATCH", name)
for name in variants:
    records = new[name + ".uart"]
    if name.endswith("-ring"):
        ref = variants[name]
        baseline = new[ref + ("0" if ref.endswith("-base") else "") + ".uart"]
        # The combined three-device test sends extra requests. Require the
        # same scheduling/IRQ markers, then let board.py validate workload counts.
        def scheduling(rows):
            return [s for s in comparable(rows) if s.startswith(
                (b"IOT ORDER", b"IOT MIGRATED", b"before_yield", b"IOT SAFE"))]
        if scheduling(records) != scheduling(baseline):
            raise ValueError(f"ring scheduling mismatch: {name}")
    print(name, *(s.decode() for s in records if s.startswith(
        (b"IOT HEAP", b"IOT ORDER", b"IOT DISPATCH", b"IOT PLACEMENT", b"IOT IRQ", b"IOT POOL"))))
