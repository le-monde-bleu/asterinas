# SPDX-License-Identifier: MPL-2.0
"""Recompute bindings from the final assembler and compare with boot evidence."""
import csv
import hashlib
import json
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))
import shutil
import subprocess
import sys
import tempfile

assert __debug__
root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
import extensions as sdk
from assembly import rust, command
from m3_fixture import thread_service, unused

out = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else root / "results/m3"
rows = []


def obj(folder, name):
    return json.loads((folder / (name + ".json")).read_text())


def sha(path):
    return hashlib.sha256(path.read_text().encode()).hexdigest()


def reproduce(d, role):
    with tempfile.TemporaryDirectory() as tmp:
        app = Path(tmp).resolve() / "app"
        if role.endswith("-service"):
            thread_service(app, role == "external-service")
        else:
            src = "window" if role in ("offset", "renamed", "pruned") else role
            shutil.copytree(
                root / "applications" / src,
                app,
                ignore=shutil.ignore_patterns("target"),
            )
            if role == "pruned":
                unused(app)
        assert sha(app / "app.toml") == sha(d / "app.toml")
        # m2_board archives both input names as system.toml. The assembler
        # includes the original relative path in the plan's input digest.
        use_product = d.parent.name != "product-public" and role not in (
            "window", "offset", "pruned", "renamed"
        )
        cfg = app / ("product.toml" if use_product else "system.toml")
        shutil.copyfile(d / "system.toml", cfg)
        _, plan, _ = sdk.inspect(cfg)
        assert rust(plan) == (d / "recipe.rs").read_text(), d
        from assembler.plan import validate_record
        assert validate_record(obj(d, "plan"), plan), d
        assert obj(d, "bindings") == plan[2].demand, d


def check(suite, role):
    public = suite == "product-public"
    d = out / suite / (role if public else "product-" + role)
    arch = "riscv64" if public else suite
    reproduce(d, role)
    info = obj(d, "bindings")
    build = obj(d, "size")
    closure = obj(d, "closure")
    uart = (d / "run.uart").read_bytes()
    assert (
        info["platform"] == arch
        and build["slack"] >= 0
        and build["iot_limit"] == 8388608
    )
    assert build["elf_sha256"] == closure["elf_sha256"]
    assert info["selected"] == closure["selected"]
    assert obj(d, "extensions")["bindings_sha256"] == sha(d / "bindings.json")
    assert build["features"] == closure["features"]
    clients = obj(d, "clients")
    assert (
        sorted(clients)
        == closure["clients"]
        == sorted("ext-" + k for k in info["client_sha256"])
    )
    for c in clients.values():
        assert "iot_api" in c["dependencies"] and set(c["dependencies"]) <= {
            "iot_api",
            "core",
            "alloc",
            "compiler_builtins",
        }
    assert all(s in uart for s in (b"IOT INIT", b"IOT PRODUCT", b"IOT DONE")), d
    assert all(
        s not in uart
        for s in (
            b"IOT IRQ",
            b"IOT ORDER",
            b"IOT SAFE",
            b"IOT SAMPLE",
            b"IOT REGISTRY",
            b"panicked",
        )
    ), d
    network = role == "industrial-gateway"
    assert ("udp" in closure["features"]) == network
    assert (b"IOT READY datagram" in uart) == network
    assert ("nic0" in info["owners"]) == network
    assert bool(closure["network_symbols"]) == network, d
    if network:
        packets = list(csv.DictReader((d / "packets.csv").read_text().splitlines()))
        status = [int(r["status"]) for r in packets]
        assert (
            len(status) == 74
            and status[:8] == [0, 1, 1, 3, 4, 5, 5, 0]
            and status[-2:] == [1, 0]
            and 2 in status[8:-2]
        )
        print(
            "UDP",
            suite,
            len(status),
            "busy",
            status.count(2),
            "network symbols",
            len(closure["network_symbols"]),
        )
    elif role in ("monitor", "actuator", "gateway"):
        frames = obj(d, "frames")
        assert frames and frames == obj(out / arch / role, "frames") == obj(
            out / arch / ("legacy-" + role), "frames"
        )
    else:
        expected = {
            "temperature": [29, 1030, 3200, 2028],
            "offset": [13, 16, 18, 19],
            "standard-service": [5, 7],
            "external-service": [10, 14],
        }.get(role, [3, 6, 8, 9])
        assert ("EXT OUTPUT " + str(expected)).encode() in uart, d
        if role.endswith("-service"):
            assert ("ext-double" in clients) == (role == "external-service")
            assert b"EXT REJECT sensor" in uart and uart.count(b"EXT SERVICE") == 2
        else:
            assert b"IOT EVENT count=4 period=3" in uart
    if role == "pruned":
        assert info["unused_packages"] == ["spare"] and closure["clients"] == [
            "ext-app"
        ]
    if role in ("pruned", "renamed"):
        base = out / arch / "product-window"
        assert (d / "recipe.rs").read_text() == (base / "recipe.rs").read_text()
        ref = obj(base, "bindings")
        for key in ("selected", "order", "view", "owners", "edges", "client_sha256"):
            assert ref[key] == info[key], key
    for key in ("system", "app"):
        assert info[key + "_sha256"] == sha(d / (key + ".toml"))
    span = build["iot_image"]
    delta = ""
    legacy = out / ("public" if public else arch) / role
    if (legacy / "size.json").exists():
        assert b"IOT SAFE" in (legacy / "run.uart").read_bytes()
        assert info["client_sha256"] == obj(legacy, "extensions")["clients"]
        delta = span - obj(legacy, "size")["iot_image"]
    rows.append(
        [
            suite,
            role,
            info["workload"]["tasks"],
            span,
            build["iot_stacks"],
            build["iot_heap"],
            build["slack"],
            delta,
        ]
    )


for arch in ("x86_64", "aarch64", "riscv64"):
    fault = (out / arch / "state.txt").read_text()
    assert "error[E0080]" in fault and "size_of" in fault
    for name in (
        "window offset renamed pruned standard-service external-service "
        "temperature industrial-gateway monitor actuator gateway"
    ).split():
        check(arch, name)
    print("PASS", arch, "11 products")
    for role in ("window", "temperature", "industrial-gateway", "monitor", "actuator", "gateway"):
        assert obj(out / arch / ("product-" + role), "bindings")["client_sha256"] == obj(
            out / "riscv64" / ("product-" + role), "bindings"
        )["client_sha256"]
for role in ("temperature", "industrial-gateway"):
    check("product-public", role)
for n in (2, 1):
    subprocess.run(
        [
            sys.executable,
            "-B",
            root / f"tests/m{n}_report.py",
            out / "m1" if n == 1 else out,
        ],
        check=True,
    )
for marker in ("PASS M1 HOST", "PASS M2 HOST"):
    assert marker in (out / "host.txt").read_text()
assert "PASS M3 HOST" in (out / "m3-host.txt").read_text()
assert "PASS S7" in (out / "udp-delay.txt").read_text()
with (out / "products.csv").open("w", newline="") as f:
    csv.writer(f, lineterminator="\n").writerows(
        [
            [
                "suite",
                "case",
                "tasks",
                "span",
                "stack_reserve",
                "heap_reserve",
                "slack",
                "delta_vs_legacy_entry",
            ],
            *rows,
        ]
    )
print("PASS", len(rows), "product boots, min slack", min(r[6] for r in rows))
