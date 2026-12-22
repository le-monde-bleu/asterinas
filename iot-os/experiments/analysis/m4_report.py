# SPDX-License-Identifier: MPL-2.0
"""Audit real publications, task traces and paired image measurements."""
import csv, hashlib, json, re, sys, shutil, tempfile, subprocess
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))

assert __debug__
root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
import extensions as sdk
from assembly import rust, command

out = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else root / "results/m4"
review = root / "critical/approval.json"


def data(folder, name):
    return json.loads((folder / (name + ".json")).read_text())


def digest(path):
    return hashlib.sha256(path.read_text().encode()).hexdigest()


def check(d, arch, case):
    mode = case.split("-")[0]
    role = "industrial-gateway" if case.endswith("-udp") else "window"
    modular = mode != "legacy"
    probe = "-" not in case
    uart = (d / "run.uart").read_bytes().decode(errors="replace")
    assert all(x in uart for x in ["IOT PRODUCT", "IOT DONE"])
    assert not any(x in uart for x in ["panicked", "EXT REJECT init", "IOT ORDER "])
    with tempfile.TemporaryDirectory() as t:
        app = Path(t).resolve() / role
        shutil.copytree(
            root / "applications" / role, app, ignore=shutil.ignore_patterns("target")
        )
        cfg = app / "system.toml"
        shutil.copyfile(d / "system.toml", cfg)
        assert digest(d / "app.toml") == digest(app / "app.toml")
        _, plan, sources = sdk.inspect(cfg, review)
        if probe:
            plan = plan.with_probes("module-probe")
        assert (d / "recipe.rs").read_text() == rust(plan), d
        assert data(d, "bindings") == plan[2].demand
        from assembler.plan import validate_record
        assert validate_record(data(d, "plan"), plan)
        assert data(d, "extensions")["clients"] == {
            k: hashlib.sha256(v.encode()).hexdigest() for k, v in sources.items()
        }
    b = data(d, "size")
    linked = data(d, "closure")
    clients = data(d, "clients")
    assert (
        linked["elf_sha256"] == b["elf_sha256"] and linked["features"] == b["features"]
    )
    assert b["slack"] >= 0 and b["iot_limit"] == 8388608
    assert (b["iot_stacks"], b["iot_heap"]) == (4194304, 1048576)
    assert b["iot_image"] + b["iot_stacks"] + b["iot_heap"] + b["slack"] == b["iot_limit"]
    assert sorted(b["features"]) == sorted(["assembled", *plan[1]]), d
    assert set(linked["clients"]) == set(clients) == {"ext-" + s for s in sources}
    for name, info in clients.items():
        allowed = (
            set()
            if name == "ext-rt-api"
            else {"ext_rt_api"} if name.startswith("ext-rt-") else {"iot_api"}
        )
        assert (
            set(info["dependencies"]) - {"core", "alloc", "compiler_builtins"}
            == allowed
        )
    assert ("modular" in b["features"]) == modular
    assert ("module-probe" in b["features"]) == probe
    if role == "window":
        assert "EXT OUTPUT [3, 6, 8, 9]" in uart
    else:
        packets = list(csv.DictReader((d / "packets.csv").read_text().splitlines()))
        status = [int(r["status"]) for r in packets]
        assert (
            len(status) == 74
            and status[:8] == [0, 1, 1, 3, 4, 5, 5, 0]
            and status[-2:] == [1, 0]
            and 2 in status[8:-2]
        )
        print("UDP", arch, case, len(status), "busy", status.count(2))
    stats = {}
    if modular:
        assert ("ext-rt-fifo" in clients) == (mode != "edf")
        assert ("ext-rt-edf" in clients) == (mode == "edf")
        assert ("ext-rt-ring" in clients) == (mode not in ("edf", "bitmap"))
        assert ("ext-rt-bitmap" in clients) == (mode == "bitmap")
        assert ("ext-rt-tiered" in clients) == (mode not in ("base", "record"))
        assert ("ext-rt-split" in clients) == (mode not in ("base", "controller"))
        stats = {
            k: int(v)
            for k, v in re.findall(
                r"(\w+)=(\d+)", " ".join(re.findall(r"M4 [^\r\n]*", uart))
            )
        }
        if probe:
            assert stats["order"] == {"bitmap": 231, "edf": 213}.get(mode, 123)
            assert (
                stats["live"],
                stats["finished"],
                stats["blocks"],
                stats["wakes"],
            ) == (1, 7, 1, 1)
            marks = ("guarded", "busy", "before_yield", "after")
            assert tuple(stats[k] for k in marks) == (0, 0, int(mode == "slice"), 1)
            assert (stats["requests"] > 0) == (mode == "slice")
            assert (stats["switches"] > 0) == (mode == "slice")
        elif role == "window":
            assert stats["live"] == stats["finished"] == 1
        else:
            assert stats["live"] == 3 and stats["blocks"] >= stats["wakes"] > 0
    ref = (
        "base"
        if probe
        else "legacy-udp" if role == "industrial-gateway" else "legacy-app"
    )
    refdir = d.parent / ref
    old = data(refdir, "size")
    assert old["rustc"] == b["rustc"]
    assert (d / "system.toml").read_text().split("[modules]")[0].strip() == (
        refdir / "system.toml"
    ).read_text().split("[modules]")[0].strip(), d
    assert (
        data(refdir, "extensions")["clients"]["app"]
        == data(d, "extensions")["clients"]["app"]
    )
    return [
        arch,
        case,
        ref,
        *[b[k] for k in ("text", "data", "bss", "iot_image", "slack")],
        b["iot_image"] - old["iot_image"],
        *[
            stats.get(k, "")
            for k in "bytes order requests switches picks live finished blocks wakes busy before_yield".split()
        ],
    ]


rows = []
for arch in ("x86_64", "aarch64", "riscv64"):
    cases = (
        "base record controller fifo bitmap edf slice legacy-app fifo-app "
        "bitmap-app edf-app legacy-udp fifo-udp edf-udp"
    )
    for case in cases.split():
        rows.append(check(out / "m4" / arch / case, arch, case))
    print("PASS", arch, 14)
with (out / "modules.csv").open("w", newline="") as f:
    csv.writer(f, lineterminator="\n").writerows(
        [
            "arch case reference text data bss span slack delta queue_state order requests switches picks live finished blocks wakes busy before_yield".split(),
            *rows,
        ]
    )
print("PASS M4", len(rows), "minimum slack", min(r[7] for r in rows))
if "--modules-only" not in sys.argv:
    text = (out / "model.log").read_text()
    assert (
        "PASS M4 HOST" in text
        and "test result: ok" in text
        and "6 passed; 0 failed" in text
        and text.count("model policy=") == 12
        and text.count("BLOCK ") == 14
    )
    subprocess.run([sys.executable, "-B", root / "tests/m3_report.py", out], check=True)
