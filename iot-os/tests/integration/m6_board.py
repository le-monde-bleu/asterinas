# SPDX-License-Identifier: MPL-2.0
"""Verify typed dispatch and execution with real samples, service calls and UDP."""
import json, os, shutil, subprocess, sys, tempfile
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))
from m2_public import run

root = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(root / "tools"), str(root)]
import extensions as sdk
from m6_fixture import fixture, cases, snapshot, peers
import time

assert __debug__
arch = sys.argv[1]
sdk.environment()
os.environ.update(IOT_ARCH=arch, IOT_ARM_ICOUNT="1", CARGO_BUILD_JOBS="3")
import board

p = Path(arch).resolve()
p.mkdir(exist_ok=True)
base = Path(os.environ.get("IOT_FLOW_RECORDS", p.parent / "records")) / "m6" / arch
review = root / "critical/approval.json"


def test(name):
    role = name.split("-")[0]
    rec = base / name
    rec.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        app = Path(tmp).resolve() / role
        cfg, vectors = fixture(app, name, arch)
        snap = sdk.inspect(cfg, review)
        profile = sdk.assemble(p, snap)
        for f in ("app.toml", "system.toml"):
            shutil.copyfile(app / f, rec / f)
        if (app / "flow/batch.rs").exists():
            shutil.copyfile(app / "flow/batch.rs", rec / "batch.rs")
    lock = p / sdk.project.BOOT / "Cargo.lock"
    lock.parent.mkdir(parents=True, exist_ok=True)
    lock.write_text(
        (root / "results/p13/developer" / arch / "temperature/boot.lock").read_text()
    )
    start = time.monotonic_ns()
    image = sdk.project.build(p, snap[1], profile, isolated=True)
    (rec / "build_ns.txt").write_text(str(time.monotonic_ns() - start))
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
    elf = (
        p
        / {
            "x86_64": sdk.project.BUNDLE,
            "aarch64": sdk.project.STAGE,
            "riscv64": sdk.project.BUNDLE.with_suffix(".elf"),
        }[arch]
    )
    symbols = subprocess.check_output(["nm", "-C", elf], text=True)

    (rec / "symbols.txt").write_text(
        "\n".join(s for s in symbols.splitlines() if "ext_flow_" in s) + "\n"
    )
    run(
        image,
        {"temp": "temperature", "udp": "industrial-gateway", "svc": "service"}[role],
        arch,
        rec,
        vectors,
        peers=peers,
    )
    print("M6 PASS", arch, name, flush=True)


before = snapshot()
for name in sys.argv[2:] or cases:
    test(name)
assert before == snapshot()
(base / "frozen.json").write_text(json.dumps(before, indent=2))
print("FROZEN", arch, len(before))
