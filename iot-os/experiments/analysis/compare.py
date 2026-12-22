# SPDX-License-Identifier: MPL-2.0
"""Check like-for-like revision inputs and derive source and image costs."""
import csv, hashlib, json, sys
from pathlib import Path

assert __debug__
out = Path(sys.argv[1]).resolve()
kit = Path(__file__).resolve().parent
if not (kit / "stats.rs").exists():
    kit = kit.parents[1] / "sdk/examples/m7"


def obj(path, name):
    return json.loads((path / (name + ".json")).read_text())


def table(name, fields, rows):
    with (out / (name + ".csv")).open("w", newline="") as f:
        csv.writer(f, lineterminator="\n").writerows([fields.split(), *rows])


epochs = []
for arch in ["x86_64", "aarch64", "riscv64"]:
    parent = out / "epoch" / arch
    ref = parent / "p13"
    b = obj(ref, "size")
    for phase in ["p13", "m3", "frozen"]:
        d = parent / phase
        size = obj(d, "size")
        for k in [
            "features",
            "rustc",
            "iot_stacks",
            "iot_heap",
            "iot_limit",
            "lock_sha256",
        ]:
            assert b[k] == size[k], (arch, phase, k)
        assert (d / "system.toml").read_text() == (ref / "system.toml").read_text()
        clients = obj(d, "extensions")["clients"]
        assert clients == obj(ref, "extensions")["clients"]
        for name in ["stats", "identity"]:
            assert (
                hashlib.sha256((kit / (name + ".rs")).read_text().encode()).hexdigest()
                in clients.values()
            )
        assert b"EXT OUTPUT [29, 29, 86, 71]" in (d / "run.uart").read_bytes()
        epochs.append(
            [
                arch,
                phase,
                *[size[k] for k in ["text", "data", "bss", "iot_image", "slack"]],
                size["iot_image"] - b["iot_image"],
                size["lock_sha256"] == b["lock_sha256"],
            ]
        )
table("epochs", "arch version text data bss span slack delta_p13 lock_equal", epochs)

source = []
for file in sorted(kit.glob("*.rs")):
    lines = file.read_text().splitlines()
    role = (
        "reviewed"
        if file.stem in {"rotate", "line", "list", "states", "cells", "bytes"}
        else "test" if file.stem == "manual" else "ordinary"
    )
    source.append(
        [
            file.name,
            role,
            len(lines),
            sum(1 for l in lines if l.strip() and not l.strip().startswith("//")),
        ]
    )
table("effort", "source trust physical nonblank_noncomment", source)
print(
    "PASS shared revision workload",
    len(epochs),
    "cases, reviewed SLOC",
    sum(r[-1] for r in source if r[1] == "reviewed"),
)
