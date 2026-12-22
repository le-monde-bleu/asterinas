# SPDX-License-Identifier: MPL-2.0
"""Manifest failures must stop before Cargo. Catalog faults are injected in memory."""
import json, shutil, subprocess, sys, tempfile
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))

assert __debug__
root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
import extensions as sdk
from demand import solve, Provider, CATALOG
from m3_fixture import unused, thread_service


def blocked(action, *expected):
    try:
        action()
    except ValueError as exc:
        assert all(e in str(exc) for e in expected), (exc, expected)
        print("BLOCK", exc)
    else:
        raise AssertionError(expected)


timer = "timer.periodic@1"
sensor = "sensor.read@1"


def without(port):
    return tuple(p for p in CATALOG if p.provides != port)


blocked(lambda: solve({sensor}, {}, without(timer)), sensor, timer, "no provider")
conflict = CATALOG + (Provider("second", timer),)
blocked(lambda: solve({sensor}, {}, conflict), sensor, timer, "ambiguous")
assert solve({sensor}, {timer: "second"}, conflict)["selected"][timer] == "second"
blocked(
    lambda: solve({sensor}, {}, without(timer) + (Provider("loop", timer, (sensor,)),)),
    sensor,
    timer,
    "cycle",
)
assert solve({sensor}, {})["reasons"][sensor] == "default"
assert solve({sensor}, {sensor: "offset-sensor"})["selected"][sensor] == "offset-sensor"

with tempfile.TemporaryDirectory() as tmp:
    work = Path(tmp).resolve()
    test = work / "startup"
    subprocess.run(
        [
            "rustc",
            "--edition=2024",
            "--test",
            root / "runtime/platform/startup.rs",
            "-o",
            test,
        ],
        check=True,
        cwd=root,
    )
    subprocess.run([test], check=True)
    app = work / "project"
    shutil.copytree(
        root / "applications/window", app, ignore=shutil.ignore_patterns("target")
    )
    cfg = app / "system.toml"
    manifest = app / "app.toml"
    original = cfg.read_text()
    raw = manifest.read_text()

    def reject(expect, text=original, decl=raw):
        cfg.write_text(text)
        manifest.write_text(decl)
        blocked(lambda: sdk.inspect(cfg), expect)

    reject("permissions.allow", original.replace('"sensor.read", ', ""))
    reject("app.requires", decl=raw.replace(sensor, "sensor.read@2"))
    reject("no provider", original + '\n[bindings]\n"sensor.read@1"="missing"')
    reject("unused bindings", original + '\n[bindings]\n"platform.nic@1"="ne2000"')
    reject(
        "uart0",
        original.replace("allow = [", 'allow = ["serial.frames","console.write",'),
        raw.replace("requires = [", 'requires = ["serial.frames@1","console.write@1",'),
    )
    reject(
        "app.model",
        original.replace("allow = [", 'allow = ["task.spawn",'),
        raw.replace("requires = [", 'requires = ["task.spawn@1",'),
    )
    reject("private platform", decl=raw.replace(sensor, "platform.clock@1"))
    reject("app.state_bytes", decl=raw.replace("64", "9000"))
    reject("modules.scheduler", original + '\n[modules]\nscheduler="fifo"')
    reject("resources.tasks", original.replace("[resources]", "[resources]\ntasks=1"))
    reject(
        "resources.outputs", original.replace("[resources]", "[resources]\noutputs=1")
    )
    reject("parameters.period_ticks", original.replace("ticks = 3", "ticks = 0"))
    reject("unknown", original + "\nunknown=true")
    reject(
        "application",
        original.replace("[application]", '[application]\npackage="my_app"'),
    )
    reject("app.toml", original.replace("app.toml", "../app.toml"))
    cfg.write_text(original)
    manifest.write_text(raw)

    def generate():
        cli = [sys.executable, "-B", root / "tools/iot-build"]
        for command in ("check", "graph", "generate"):
            out = subprocess.check_output(cli + [command, cfg], text=True)
            if command == "graph":
                assert "sensor.read@1 -> simulated-sensor" in out
        export = Path(out.strip())
        binding = json.loads((export / "bindings.json").read_text())
        recipe = (export / "target/iot-profile.rs").read_text()
        assert "const SERVICE: bool = false;" in recipe
        assert "const PUBLISH: bool = true;" in recipe
        assert "const PRODUCT: bool = true;" in recipe
        order = binding["order"]
        for key, edges in binding["edges"].items():
            assert all(order.index(dep) < order.index(key) for dep in edges)
        return binding, recipe

    first = generate()
    assert generate() == first
    cfg.write_text(original.replace('"window"', '"other"'))
    named = generate()
    for b in (first, named):
        b[0].pop("system_sha256")
    assert first == named
    # Rename the actual component registration as well as the deployment.
    desc = app / "app/component.toml"
    descriptor = desc.read_text()
    cfg.write_text(original.replace("my_app", "renamed"))
    manifest.write_text(raw.replace("my_app", "renamed"))
    desc.write_text(descriptor.replace("my_app", "renamed"))
    alias, same_recipe = generate()
    assert alias["selected"] == first[0]["selected"] and same_recipe == first[1]
    manifest.write_text(raw)
    desc.write_text(descriptor)
    cfg.write_text(original + unused(app))
    pruned, recipe = generate()
    assert pruned["unused_packages"] == ["spare"] and recipe == first[1]
    assert "platform.nic@1" not in pruned["selected"]
    print("PASS deterministic output, rename, capability view and unused client")
    for folder in sorted((root / "applications").glob("*/product.toml")):
        for arch in ("aarch64", "riscv64", "x86_64"):
            target = work / f"{folder.parent.name}-{arch}"
            shutil.copytree(
                folder.parent, target, ignore=shutil.ignore_patterns("target")
            )
            config = target / "product.toml"
            config.write_text(config.read_text().replace("riscv64", arch))
            snap = sdk.inspect(config)
            assert snap[1][2].demand["platform"] == arch
            assert set(snap[2]) == {"app"}
    service = work / "pair"
    thread_service(service, True)
    config = service / "product.toml"
    graph = sdk.inspect(config)[1][2]
    assert graph["port.Routine"] == graph["port.Injector"] == ["ext-double"]
    desc = service / "components/double/component.toml"
    desc.write_text(desc.read_text().replace('"service"', '"datagram"'))
    blocked(lambda: sdk.inspect(config), "service.call@1", "expected service")
    for path in [root/"src/lib.rs", *(root/"runtime").rglob("*.rs")]:
        if "platform" in path.parts:
            continue
        for line in path.read_text().splitlines():
            assert "ostd::" not in line or (
                path.name == "lib.rs" and line == "#[ostd::main]"
            ), (path, line)
print("PASS M3 HOST")
