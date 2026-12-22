# SPDX-License-Identifier: MPL-2.0
"""Independent queue, record and controller substitutions under actual OSTD."""
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))
import os, sys, shutil, json, re, tempfile
from m2_public import run

root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
import extensions as sdk

assert __debug__
arch = sys.argv[1]
sdk.environment()
os.environ.update(IOT_ARCH=arch, IOT_ARM_ICOUNT="1", CARGO_BUILD_JOBS="3")
p = Path(arch).resolve()
p.mkdir(exist_ok=True)
base = p.parent / "records" / "m4" / arch
review = root / "critical/approval.json"


def test(name):
    role = "industrial-gateway" if name.endswith("-udp") else "window"
    mode = name.split("-")[0]
    probe = "-" not in name
    source = root / "applications" / role
    rec = base / name
    rec.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        app = Path(tmp) / role
        shutil.copytree(source, app, ignore=shutil.ignore_patterns("target"))
        text = (app / "product.toml").read_text().replace('"riscv64"', f'"{arch}"')
        if mode != "legacy":
            policy = mode if mode in ("bitmap", "edf") else "fifo"
            choices = (
                (root / "applications/window" / (policy + ".toml"))
                .read_text()
                .split("[modules]")[1]
            )
            if mode in ("base", "controller"):
                choices = choices.replace("rt.split", "rt.fixed")
            if mode in ("base", "record"):
                choices = choices.replace("rt.tiered", "rt.ordered")
            if mode == "slice":
                choices = choices.replace("quantum = 0", "quantum = 1")
            text += "\n[modules]" + choices
        cfg = app / "system.toml"
        cfg.write_text(text)
        snap = sdk.inspect(cfg, review)
        if probe:
            snap = sdk.instrument(snap, "module-probe")
        profile = sdk.assemble(p, snap)
        for file in ("app.toml", "system.toml"):
            shutil.copyfile(app / file, rec / file)
    lock = p / sdk.project.BOOT / "Cargo.lock"
    lock.parent.mkdir(parents=True, exist_ok=True)
    lock.write_text(
        (root / "results/p13/developer" / arch / "temperature/boot.lock").read_text()
    )
    image = sdk.project.build(p, snap[1], profile, isolated=True)
    sdk.fingerprints(p)
    for f in (
        "bindings.json",
        "inputs.json",
        "closure.json",
        "size.json",
        "clients.json",
        "extensions.json",
    ):
        shutil.copyfile(p / f, rec / f)
    for f in ("recipe.rs", "plan.json"):
        shutil.copyfile(profile / f, rec / f)
    run(image, role, arch, rec, json.loads((source / "vectors.json").read_text()))
    log = (rec / "run.uart").read_bytes().decode(errors="replace")
    if probe:
        expected = {"bitmap": 231, "edf": 213}.get(mode, 123)
        assert f"M4 order={expected}" in log, log[-650:]
        assert f"M4 guarded=0 busy=0 before_yield={int(mode=='slice')} after=1" in log, log[
            -650:
        ]
        assert "M4 live=1 finished=7 blocks=1 wakes=1" in log, log[-650:]
    if mode != "legacy" and role == "window":
        assert "M4 live=1" in log
    print("M4 PASS", arch, name, flush=True)


for case in (
    sys.argv[2:]
    or "base record controller fifo bitmap edf slice legacy-app fifo-app bitmap-app edf-app legacy-udp fifo-udp edf-udp".split()
):
    test(case)
