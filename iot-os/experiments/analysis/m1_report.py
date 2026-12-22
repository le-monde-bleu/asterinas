# SPDX-License-Identifier: MPL-2.0
"""Validate M1 archives, compare only matching P13 recipes."""
import csv, json, sys
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))

assert __debug__
root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
from assembler.plan import legacy_view

out = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "results/m1"
cases = "standard selector mapper extensions temperature starter denied S1 S2 S3 S4 S5 S6 S7 S8 industry custom quantum cooperative switch".split()
rows = []
for arch in ("x86_64", "aarch64", "riscv64"):
    base = out / arch
    assert "DisabledLocalIrqGuard" in (base / "guard.txt").read_text()
    for case in cases:
        rec = base / case
        old = root / "results/p13/developer" / arch / case
        build = json.loads((rec / "size.json").read_text())
        assert build["iot_limit"] == 8388608 and build["slack"] >= 0
        uart = (
            rec / ("kernel.uart" if case in ("S7", "S8") else "run.uart")
        ).read_bytes()
        assert b"IOT DONE" in uart and b"EXT REJECT selector" not in uart, (arch, case)
        if (rec / "replay.txt").exists():
            assert "PASS" in (rec / "replay.txt").read_text(), case
        else:
            run = json.loads((rec / "qemu.json").read_text())
            assert all(x.encode() in uart for x in run["expected"])
            assert run["exit"] == (33 if arch == "x86_64" else 0)
        delta = ""
        if (old / "size.json").exists():
            ref = json.loads((old / "size.json").read_text())
            assert all(
                ref[key] == build[key] for key in ("features", "lock_sha256", "rustc")
            ), (arch, case)
            assert json.loads((old / "plan.json").read_text()) == legacy_view(json.loads(
                (rec / "plan.json").read_text()
            ))
            delta = build["iot_image"] - ref["iot_image"]
        rows.append(
            [
                arch,
                case,
                build["text"],
                build["data"],
                build["bss"],
                build["iot_image"],
                delta,
                build["slack"],
            ]
        )
    print("PASS", arch, len(cases), "images")
with (out / "summary.csv").open("w", newline="") as f:
    csv.writer(f, lineterminator="\n").writerows(
        [["arch", "case", "text", "data", "bss", "span", "delta_P13", "slack"], *rows]
    )
print(
    "matched", sum(r[-2] != "" for r in rows), "minimum slack", min(r[-1] for r in rows)
)
