# SPDX-License-Identifier: MPL-2.0
"""Verify archived UART outcomes, binding provenance and protocol equivalence."""
import csv, hashlib, json, sys
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))

assert __debug__
root = Path(__file__).resolve().parents[2]
out = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "results/m2"
rows = []


def obj(folder, name):
    return json.loads((folder / name).read_text())


def validate(d, name):
    uart = (d / "run.uart").read_bytes()
    assert b"IOT DONE" in uart and b"EXT REJECT selector" not in uart, d
    if name == "temperature":
        assert b"EXT OUTPUT [29, 1030, 3200, 2028]" in uart and b"period=3" in uart
    if name == "industrial-gateway":
        requests = list(csv.DictReader((d / "packets.csv").read_text().splitlines()))
        status = [int(r["status"]) for r in requests]
        assert len(status) == 74 and status[:8] == [0, 1, 1, 3, 4, 5, 5, 0]
        assert 2 in status[8:-2] and status[-2:] == [1, 0]
        print("PASS overload", d.parent.name, status.count(2), "busy / 74")
    if name in ("event", "thread", "custom"):
        assert (
            "EXT OUTPUT "
            + {"event": "[4, 6]", "thread": "[5, 7]", "custom": "[26, 46]"}[name]
        ).encode() in uart
    size = obj(d, "size.json")
    assert size["slack"] >= 0 and size["iot_limit"] == 8388608
    clients = obj(d, "clients.json")
    meta = obj(d, "extensions.json")
    for client, item in clients.items():
        assert "iot_api" in item["dependencies"]
        assert set(item["dependencies"]) <= {
            "iot_api",
            "core",
            "alloc",
            "compiler_builtins",
        }
    assert set(clients) == {"ext-" + key for key in meta["clients"]}
    if (root / "applications" / name).is_dir():
        src = root / "applications" / name / "app/src/lib.rs"
        assert (
            meta["clients"]["app"]
            == hashlib.sha256(src.read_text().encode()).hexdigest()
        )
    if name == "custom":
        assert (
            meta["clients"]["events"]
            == hashlib.sha256(
                (root / "tests/fixtures/m2_mapper.rs").read_text().encode()
            ).hexdigest()
        )
    rows.append(
        [
            d.parent.name,
            name,
            size["iot_image"],
            size["slack"],
            " ".join(sorted(clients)),
        ]
    )


for arch in ("x86_64", "aarch64", "riscv64"):
    for role in ("monitor", "actuator", "gateway"):
        external = out / arch / role
        legacy = out / arch / ("legacy-" + role)
        validate(external, role)
        validate(legacy, legacy.name)
        assert obj(external, "plan.json")["graph"]["port.Logic"] == ["ext-app"]
        assert "port.Logic" not in obj(legacy, "plan.json")["graph"]
        frames = obj(external, "frames.json")
        assert frames and frames == obj(legacy, "frames.json")
        print("PASS differential", arch, role, len(frames))
    for role in (
        "temperature",
        "industrial-gateway",
        "event",
        "thread",
        "udp",
        "custom",
    ):
        validate(out / arch / role, role)
for role in ("temperature", "industrial-gateway"):
    validate(out / "public" / role, role)
with (out / "summary.csv").open("w", newline="") as f:
    csv.writer(f, lineterminator="\n").writerows(
        [["arch_or_suite", "case", "span", "slack", "clients"], *rows]
    )
print("PASS", len(rows), "boots, minimum slack", min(r[3] for r in rows))
