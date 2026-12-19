# SPDX-License-Identifier: MPL-2.0
"""Compare check.sh outputs. All deltas are kernel assembly minus P2, in bytes."""
import re
import sys
import tarfile
from pathlib import Path


def table(folder, file):
    rows = (folder / file).read_text().splitlines()[1:]
    return {name: list(map(int, fields)) for name, *fields in map(str.split, rows)}


old, new = map(Path, sys.argv[1:])
a, b = [(p / "trusted.tsv").read_text().splitlines() for p in (old, new)]
if [r.replace("\tassembly,cvm_guest,default\t", "\tcvm_guest,default\t")
        if r.startswith("ostd\t") else r for r in a] != b or a == b:
    raise SystemExit("expected only the removal of ostd/assembly")
print("Matched", len(a) - 1, "platform packages except ostd/assembly")
s, t = (table(p, "sizes.txt") for p in (old, new))
u, v = (table(p, "budget.txt") for p in (old, new))
if len(s) != 11 or not s.keys() == t.keys() == u.keys() == v.keys():
    raise SystemExit("image mismatch")
print("image text data bss iso span slack")
for k in s:
    if u[k][1:4] != v[k][1:4]:
        raise SystemExit("budget assumptions changed")
    print(k, *(y-x for x, y in zip(s[k] + [u[k][0], u[k][-1]],
                                    t[k] + [v[k][0], v[k][-1]], strict=True)))


def markers(folder):
    def normalize(data):
        rows = re.findall(rb"IOT [ -~]+", data)
        if not rows or rows[-1] != b"IOT DONE":
            raise SystemExit("missing completion marker")
        return [re.sub(rb"^IOT (EVENT|SAMPLE|SLICE requests=).*", rb"IOT \1", row)
                if not row.startswith(b"IOT IRQ ") else row.split()[-1] for row in rows]

    if (folder / "serial.tar.gz").exists():
        with tarfile.open(folder / "serial.tar.gz") as archive:
            return {p.name: normalize(archive.extractfile(p).read())
                    for p in archive if p.name.endswith(".uart")}
    return {p.name: normalize(p.read_bytes()) for p in folder.glob("*.uart")}


left, right = markers(old), markers(new)
if len(left) != 13 or left.keys() != right.keys():
    raise SystemExit("boot set mismatch")
for name in sorted(left):
    if left[name] != right[name]:
        raise SystemExit(f"marker mismatch: {name}")
    print("MATCH", name, len(left[name]), "markers excluding timestamps and slice count")
