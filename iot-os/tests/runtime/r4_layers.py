# SPDX-License-Identifier: MPL-2.0
"""Compile the complete core with only its contracts, then check staged app inputs."""
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))
import json, re, subprocess, sys, tempfile, tomllib

assert __debug__
root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
from assembly import migrate
import extensions as sdk


def compile_core(work):
    common = [
        "rustc",
        "--edition=2024",
        "--crate-type=lib",
        "--out-dir",
        work,
        "-Funsafe-code",
    ]
    extern = []
    for name, source in [
        ("iot_api", "crates/api/src/lib.rs"),
        ("ext_rt_api", "contracts/rt/src/lib.rs"),
        ("ext_mem_api", "contracts/memory/src/lib.rs"),
        ("ext_flow_api", "contracts/flow/src/lib.rs"),
    ]:
        subprocess.run(
            [*common, "--crate-name", name, root / source], check=True, cwd=root
        )
        extern += ["--extern", f"{name}={work}/lib{name}.rlib"]
    core = root / "runtime/core"
    mods = ["#![no_std]", "#![allow(dead_code, unused_imports)]"]
    for f in sorted(core.rglob("*.rs")):
        if f.name in ("gate.rs", "ready.rs"):
            continue  # included by dispatch and assembly
        name = f.stem if f.name != "mod.rs" else f.parent.name
        mods.append(f'#[path="{f.as_posix()}"] mod {name};')
    entry = work / "core_only.rs"
    entry.write_text("\n".join(mods))
    subprocess.run(
        [
            *common,
            *extern,
            "--cfg",
            'feature="flow"',
            "--cfg",
            'feature="mem-pool"',
            "--cfg",
            'feature="gateway"',
            entry,
        ],
        check=True,
        cwd=root,
    )
    print(
        "PASS core links against four value interfaces without OSTD or concrete providers"
    )


def verify(target, expected):
    assert not (target / "tests").exists()
    assert (target / "runtime/platform/ostd/heap_probe.rs").is_file()
    manifest = tomllib.loads((target / "Cargo.toml").read_text())
    features = manifest["dependencies"]["iot-apps"]["features"]
    assert features == ["selected", *sorted(expected)], features
    actual = {
        p.relative_to(target / "applications").as_posix()
        for p in (target / "applications").rglob("*.rs")
    }
    wanted = {"compat.rs"} | {
        "session.rs" if n == "session" else f"{n}/app/src/lib.rs" for n in expected
    }
    assert actual == wanted, (actual, wanted)
    inputs = json.loads((target / "inputs.json").read_text())["sources"]
    assert {
        Path(k).as_posix() for k in inputs if Path(k).parts[0] == "applications"
    } == {"applications/" + k for k in wanted}
    print("PASS", target.name, sorted(wanted))


with tempfile.TemporaryDirectory() as td:
    work = Path(td)
    compile_core(work)
    for f in (root / "runtime").rglob("*.rs"):
        src = f.read_text()
        assert "tests/" not in src and "experiments/" not in src, f
        if "platform" not in f.relative_to(root).parts:
            assert "ostd::" not in src, f
        if "core" in f.relative_to(root).parts:
            assert not re.search(
                r"\b(?:platform|recipe|iot_apps|iot_components)::", src
            ), f
    platform = (root / "runtime/platform/ostd/mod.rs").read_text()
    assert "crate::" not in platform
    for name in ["base", "monitor", "actuator", "gateway", "udp", "udp,mixed"]:
        flags = "" if name == "base" else name
        target = work / name
        sdk.project.generate(target, migrate(flags, "x86_64"))
        wanted = (
            {"monitor", "actuator", "session"}
            if name == "udp"
            else (
                {"monitor", "actuator"}
                if name == "udp,mixed"
                else set() if name == "base" else {name}
            )
        )
        verify(target, wanted)
    for app in [
        "temperature",
        "industrial-gateway",
        "monitor",
        "actuator",
        "gateway",
        "window",
    ]:
        target = work / ("external-" + app)
        snap = sdk.inspect(root / "applications" / app / "system.toml")
        sdk.assemble(target, snap)
        verify(target, set())
        assert "app" in snap[2]
    print("R4_LAYERS_OK")
