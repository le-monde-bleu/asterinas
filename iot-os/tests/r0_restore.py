# SPDX-License-Identifier: MPL-2.0
"""Recover the mixed M7 archive line endings in an isolated Linux build copy."""
import hashlib
import json
import sys
from pathlib import Path

assert __debug__
tree, archive = [Path(a).resolve() for a in sys.argv[1:]]
assert (
    tree.name == "iot-os"
    and not (tree.parent / ".git").exists()
    and not (tree / ".git").exists()
)
seal = json.loads((archive / "m7/x86_64/seal.json").read_text())
inputs = json.loads((archive / "m4/x86_64/fifo/inputs.json").read_text())["sources"]
assert all(seal.get(k) == h for k, h in inputs.items())
changes = {}
for key, digest in seal.items():
    p = tree / key
    assert p.resolve() == p and p.is_relative_to(tree)
    if not p.is_file():
        assert key not in inputs, key
        continue
    if key in ("README.md", "OSTD_INVARIANTS.md") or key.startswith(
        ("results/", "docs/")
    ):
        continue
    data = p.read_bytes()
    lf = data.replace(b"\r\n", b"\n")
    for candidate in [data, lf, lf.replace(b"\n", b"\r\n")]:
        if hashlib.sha256(candidate).hexdigest() == digest:
            if candidate != data:
                changes[p] = candidate
            break
    else:
        raise ValueError(f"not a line ending difference: {key}")
for path, content in changes.items():
    print(
        path.relative_to(tree),
        hashlib.sha256(path.read_bytes()).hexdigest(),
        hashlib.sha256(content).hexdigest(),
    )
    path.write_bytes(content)
print("PASS M7 source inputs", len(inputs), "restored", len(changes))
