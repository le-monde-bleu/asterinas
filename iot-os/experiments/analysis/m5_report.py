# SPDX-License-Identifier: MPL-2.0
"""Verify assembly and symbol provenance alongside paired memory experiments."""
import csv, hashlib, json, re, shutil, subprocess, sys, tempfile
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))

assert __debug__
root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
import extensions as sdk
from assembly import rust, command
from m3_fixture import thread_service

out = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else root / "results/m5"
review = root / "critical/approval.json"
cases = (
    "probe-binary-slabs probe-binary-pages gateway-old-old gateway-bits-old gateway-old-slabs "
    "gateway-bits-pages gateway-bits-slabs gateway-binary-pages gateway-binary-slabs "
    "service-old-old service-bits-pages service-bits-slabs service-binary-pages service-binary-slabs "
    "joint-binary-slabs abort-bits-pages"
).split()


def obj(d, k):
    return json.loads((d / (k + ".json")).read_text())


def verify(arch, name):
    role, pool, heap = name.split("-")
    d = out / "m5" / arch / name
    ref = "service-old-old" if role == "service" else "gateway-old-old"
    baseline = d.parent / ref
    with tempfile.TemporaryDirectory() as tmp:
        app = Path(tmp).resolve() / role
        if role == "service":
            thread_service(app, False)
        else:
            shutil.copytree(
                root / "applications/gateway",
                app,
                ignore=shutil.ignore_patterns("target"),
            )
        assert (app / "app.toml").read_text() == (d / "app.toml").read_text()
        cfg = app / "system.toml"
        shutil.copyfile(d / "system.toml", cfg)
        _, plan, sources = sdk.inspect(cfg, review)
        if role in ("probe", "abort"):
            plan = plan.with_probes("mem-" + role)
        assert plan[0]["system.platform"] == arch
        assert (d / "recipe.rs").read_text() == rust(plan)
        from assembler.plan import validate_record
        assert validate_record(obj(d, "plan"), plan)
        bindings = obj(d, "bindings")
        assert bindings == plan[2].demand
        assert bindings["client_sha256"] == obj(baseline, "bindings")["client_sha256"]
        assert obj(d, "extensions")["clients"] == {
            k: hashlib.sha256(v.encode()).hexdigest() for k, v in sources.items()
        }
    clients = obj(d, "clients")
    linked = obj(d, "closure")
    assert set(clients) == set(linked["clients"]) == {"ext-" + k for k in sources}
    assert linked["selected"] == bindings["selected"]
    assert ("modular" in plan[1]) == (role == "joint")
    selected = bindings.get("memory", {}).get("selected", {})
    assert selected == {
        k: v for k, v in [("pool", pool), ("global_heap", heap)] if v != "old"
    }
    assert bindings["selected"]["heap.global@1"] == (
        "slab" if heap == "old" else "ext-mem-" + heap
    )
    for c, info in clients.items():
        expected = {"iot_api"}
        for prefix in ("mem", "rt"):
            if c.startswith("ext-" + prefix + "-"):
                expected = set() if c.endswith("-api") else {"ext_" + prefix + "_api"}
        assert (
            set(info["dependencies"]) - {"core", "alloc", "compiler_builtins"}
            == expected
        )
    b = obj(d, "size")
    base = obj(baseline, "size")
    assert b["rustc"] == base["rustc"] and b["elf_sha256"] == linked["elf_sha256"]
    assert b["features"] == linked["features"] == sorted(["assembled", *plan[1]])
    assert (b["iot_limit"], b["iot_stacks"], b["iot_heap"]) == (
        8388608,
        4194304,
        1048576,
    )
    assert b["slack"] >= 0 and b["slack"] + b["iot_image"] == 3145728
    symbols = (d / "symbols.txt").read_text()
    for sym in ("__GLOBAL_HEAP_ALLOCATOR_REF", "__global_heap_slot_info_from_layout"):
        assert sum(line.endswith(" " + sym) for line in symbols.splitlines()) == 1, (
            d,
            sym,
        )
    for impl in ("bits", "binary", "pages", "slabs"):
        assert ("ext_mem_" + impl + "::" in symbols) == (impl in (pool, heap)), (
            d,
            impl,
        )
    log = (d / "run.uart").read_bytes().decode(errors="replace")
    stats = {}
    if role == "abort":
        assert (
            "M5 INJECT" in log
            and "IOT DONE" not in log
            and "allocation unexpectedly" not in log
        )
        assert "Heap allocation error" in log.split("M5 INJECT")[-1]
        assert int((d/"exit.txt").read_text()) != -9
    else:
        assert "IOT PRODUCT" in log and "IOT DONE" in log and "panicked" not in log
        if role == "service":
            offset = {"bits": 224, "binary": 16, "old": 16}[pool]
            assert (
                log.count(f"EXT SERVICE offset={offset} ok=true") == 2
                and "EXT OUTPUT [5, 7]" in log
            )
        else:
            assert obj(d, "frames") == obj(baseline, "frames")
            assert len(obj(d, "frames")[-1][0]) == 3 and "IOT POOL peak=3" in log
            assert (
                "IOT FRAMES free=256" in log
                and "IOT PLACEMENT first=" + str(224 if pool == "bits" else 0) in log
            )
        if role == "joint":
            assert "M4 live=4" in log
        if role == "probe":
            line = next(s for s in log.splitlines() if "M5 HEAP" in s)
            stats = {k: int(v) for k, v in re.findall(r"(\w+)=(\d+)", line)}
            assert stats["boot"] > 0 and stats["alloc"] == stats["free"] >= 2216
            assert stats["pages"] == stats["returned"] > 0 and stats["peak"] > 0
            assert stats["classes"] == (8 if heap == "slabs" else 0)
            assert (stats["small"] > 0) == (heap == "slabs")
    return [
        arch,
        name,
        ref,
        *[b[k] for k in ("text", "data", "bss", "iot_image", "slack")],
        b["iot_image"] - base["iot_image"] if role not in ("probe", "abort") else "",
        *[
            stats.get(k, "")
            for k in "boot alloc free pages returned small peak state".split()
        ],
    ]


rows = []
for arch in ("x86_64", "aarch64", "riscv64"):
    for case in cases:
        rows.append(verify(arch, case))
    print("PASS M5", arch, len(cases) - 1, "boots and one expected abort")
host = (out / "memory-host.txt").read_text()
assert "PASS M5 HOST" in host and "error[E0382]" in host and host.count("BLOCK ") == 16
assert "6 passed; 0 failed" in (out / "memory.txt").read_text()
with (out / "memory.csv").open("w", newline="") as f:
    csv.writer(f, lineterminator="\n").writerows(
        [
            "arch case reference text data bss span slack delta boot alloc free pages returned small peak state".split(),
            *rows,
        ]
    )
if "--memory-only" not in sys.argv:
    subprocess.run([sys.executable, "-B", root / "tests/m4_report.py", out], check=True)
