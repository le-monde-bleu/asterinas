# SPDX-License-Identifier: MPL-2.0
"""Rebuild manifests and verify independent QEMU traces, client closure and cost."""
import csv, hashlib, json, re, struct, subprocess, sys, tempfile
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))

assert __debug__
root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
import extensions as sdk
from assembly import rust, command
from m6_fixture import fixture, cases

out = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else root / "results/m6"


def obj(d, name):
    return json.loads((d / (name + ".json")).read_text())


def packets(d, v):
    with (d / "packets.csv").open() as f:
        rows = [list(map(int, r)) for r in list(csv.reader(f))[1:]]
    fixed = v["requests"] + v["recovery"]
    assert [
        r[:4] for r in rows[: len(v["requests"])] + rows[-len(v["recovery"]) :]
    ] == fixed
    start = len(v["requests"])
    for n in v["bursts"]:
        group = rows[start : start + v["width"]]
        assert sorted(r[:3] for r in group) == sorted(
            [k % 3, k, 90 if k % 4 == 0 else 10] for k in range(n, n + v["width"])
        )
        assert all(r[3] == 2 or r[3] == int(r[2] >= 80) for r in group)
        start += len(group)
    assert start + len(v["recovery"]) == len(rows) == 74
    assert {r[4] for r in rows} == {0, 1, 255}
    assert all((r[4] == 255) == (r[3] == 2) and r[6] > 0 for r in rows)
    samples = obj(d, "peers")
    assert len(samples) == 4 and len({x[0] for x in samples}) == 2
    for j, (port, q, r) in enumerate(samples):
        i = j % 2
        msg = struct.pack("!2sBBII", b"GW", i, 1, 300 + j // 2, [9, 96][i])
        reply = bytes.fromhex(r)
        assert port == samples[i][0] and q == msg.hex() and len(reply) == 16
        assert (
            reply[:9] == msg[:8] + bytes([i]) and reply[9] < 2 and reply[12:] == msg[8:]
        )
    return sum(r[3] == 2 for r in rows)


def verify(arch, name):
    role, mode, *params = name.split("-")
    d = out / "m6" / arch / name
    with tempfile.TemporaryDirectory() as tmp:
        app = Path(tmp).resolve() / role
        cfg, v = fixture(app, name, arch)
        for f in ["app.toml", "system.toml"]:
            assert (app / f).read_text() == (d / f).read_text()
        if mode == "batch":
            assert (app / "flow/batch.rs").read_text() == (d / "batch.rs").read_text()
        _, plan, sources = sdk.inspect(cfg, root / "critical/approval.json")
        from assembler.plan import validate_record
        assert validate_record(obj(d, "plan"), plan)
        assert (d / "recipe.rs").read_text() == rust(plan)
        info = obj(d, "bindings")
        assert info == plan[2].demand
        assert obj(d, "extensions")["clients"] == {
            k: hashlib.sha256(s.encode()).hexdigest() for k, s in sources.items()
        }
    clients = obj(d, "clients")
    linked = obj(d, "closure")
    assert set(clients) == set(linked["clients"]) == {"ext-" + k for k in sources}
    assert linked["selected"] == info["selected"]
    for c, meta in clients.items():
        expected = {"iot_api"}
        for prefix in ("mem", "rt", "flow"):
            if c.startswith("ext-" + prefix + "-"):
                expected = set() if c.endswith("-api") else {"ext_" + prefix + "_api"}
        assert (
            set(meta["dependencies"]) - {"core", "alloc", "compiler_builtins"}
            == expected
        )
    b = obj(d, "size")
    ref = role + "-old"
    base = obj(d.parent / ref, "size")
    assert b["rustc"] == base["rustc"] and b["elf_sha256"] == linked["elf_sha256"]
    assert b["features"] == linked["features"] == sorted(["assembled", *plan[1]])
    assert (b["iot_limit"], b["iot_stacks"], b["iot_heap"]) == (
        8388608,
        4194304,
        1048576,
    )
    assert b["slack"] >= 0 and b["iot_image"] + b["slack"] == 3145728
    log = (d / "run.uart").read_bytes().decode(errors="replace")
    assert "IOT DONE" in log and "panicked" not in log
    busy = ""
    if role == "udp":
        busy = packets(d, v)
        assert f"IOT DATAGRAM handled={78-busy} busy={busy} " in log
    else:
        assert "EXT OUTPUT " + str(v["expected"]) in log
    sym = (d / "symbols.txt").read_text()
    stats = {}
    if mode == "old":
        assert "M6 " not in log and not sym.strip()
    else:
        for impl in (
            "basic",
            "scaled",
            "dense",
            "sparse",
            "event",
            "workers",
            "clientbatch",
        ):
            assert ("ext_flow_" + impl + "::" in sym) == (
                "ext-flow-" + impl in clients
            ), (d, impl)
        stats = {
            k: int(x)
            for k, x in re.findall(
                r"(\w+)=(\d+)",
                "\n".join(l for l in log.splitlines() if l.startswith("M6 ")),
            )
        }
        assert stats["dispatch"] == (
            {"temp": 4, "svc": 2}.get(role) if role != "udp" else 78 - busy
        )
        assert stats["failed"] == (2 if role == "svc" else 0)
        assert stats["trace"] == (2112 if mode in ("joint", "sparse") else 1221)
        assert stats["dispatch_counter"] > 0
        if role == "svc":
            assert re.findall(r"EXT SERVICE offset=(\d+) ok=(\w+)", log) == [
                ("16", x) for x in ("false", "false", "true", "true")
            ]
        else:
            workers = (
                (1 if role == "temp" else 2) if mode in ("workers", "joint") else 0
            )
            assert stats["workers"] == workers and stats["pending"] == 0
            if role == "temp":
                assert f"EXT ORDER 1 finalized={workers+1}" in log
        if mode == "joint":
            assert "M4 live=1" in log
    return [
        arch,
        name,
        ref,
        *[b[k] for k in ("text", "data", "bss", "iot_image", "slack")],
        b["iot_image"] - base["iot_image"],
        busy,
        *[stats.get(k, "") for k in fields],
        int((d / "build_ns.txt").read_text()),
    ]


fields = (
    "dispatch failed trace workers router_bytes executor_bytes dispatch_counter".split()
)
rows = []
for arch in ("x86_64", "aarch64", "riscv64"):
    seal = obj(out / "m6" / arch, "frozen")
    assert seal == obj(out / "m6/riscv64", "frozen") and "runtime/core/gate.rs" in seal
    for case in cases:
        rows.append(verify(arch, case))
    print("PASS M6", arch, len(cases), "boots, frozen files", len(seal))
host = (out / "flow-host.txt").read_text()
assert "PASS M6 HOST 19" in host and host.count("BLOCK ") == 13
assert "5 passed; 0 failed" in (out / "flow-model.txt").read_text()
with (out / "flow.csv").open("w", newline="") as f:
    csv.writer(f, lineterminator="\n").writerows(
        [
            [
                "arch",
                "case",
                "reference",
                "text",
                "data",
                "bss",
                "span",
                "slack",
                "delta",
                "busy",
                *fields,
                "build_ns",
            ],
            *rows,
        ]
    )
if "--flow-only" not in sys.argv:
    subprocess.run([sys.executable, "-B", root / "tests/m5_report.py", out], check=True)

    if (out / "history.csv").is_file():
        subprocess.run(
            [sys.executable, "-B", root / "tests/m6_history.py", out], check=True
        )
