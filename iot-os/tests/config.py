# SPDX-License-Identifier: MPL-2.0
"""Run from iot-os with python3 -B tests/config.py."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from assembly import CAT, ROOT, dependencies, migrate, resolve, rust, serialize

if not __debug__:
    raise SystemExit("run without -O")


def cli(*args):
    return subprocess.check_output(
        [sys.executable, "-B", ROOT / "tools/iot-build", *args], text=True
    )


def reject(label, action, expected):
    try:
        action()
    except ValueError as e:
        assert expected in str(e), (label, e)
        print("REJECT", label, expected)
    else:
        raise AssertionError(label)


def config_tests(tmp):
    assert json.loads(cli("list")) == CAT
    for path in sorted((ROOT / "examples").glob("*.toml")):
        source = path.read_text()
        assert "timer" in cli("graph", path)
        assert "features" in cli("check", path)
        for arch in CAT["platforms"]:
            d = resolve(source)[0]
            d["system.platform"] = arch
            plan = resolve(serialize(d))
            assert plan[0] == d and rust(plan) == rust(resolve(serialize(d)))
            assert plan[1:] == migrate(",".join(plan[1]), arch)[1:]
            assert path.stem == d["application.package"]
        print("PASS", path.stem, "three targets")
    external = tmp / "system.toml"
    external.write_text((ROOT / "examples/gateway.toml").read_text())
    project = Path(cli("generate", external).strip())
    again = Path(cli("generate", external).strip())
    assert project.is_relative_to(tmp) and project != again and project.parent == again.parent
    for name in (
        "target/iot-profile.rs",
        "Cargo.toml",
        "Cargo.lock",
        "system.toml",
        "src/lib.rs",
        "audit.py",
    ):
        assert (project / name).read_bytes() == (again / name).read_bytes()
    assert (project / "target/iot-profile.rs").read_text() == rust(resolve(external.read_text()))
    assert (project / "src/lib.rs").read_bytes() == (ROOT / "src/lib.rs").read_bytes()
    external.write_text(external.read_text().replace("best-fit", "buddy"))
    assert project.parent != Path(cli("generate", external).strip()).parent
    plain = resolve((ROOT / "examples/base.toml").read_text())[0]
    for key, val, why in [
        ("system.version", 2, "system.version"),
        ("system.platform", "arm", "system.platform"),
        ("system.name", "../tmp", "system.name"),
        ("scheduler.name", "typo", "unknown field"),
        ("scheduler.capacity", 7, "scheduler.capacity"),
        ("task.max_tasks", True, "expected int"),
        ("task.attributes", [], "requires priority"),
        ("task.attributes", ["priority"] * 2, "requires priority"),
        ("scheduler.quantum", 1, "scheduler.quantum"),
        ("execution.model", "event", "execution.model"),
        ("scheduler.policy", "impl Foo {}", "scheduler.policy"),
        ("services.timer", False, "kernel -> timer"),
        ("memory.placement", "buddy", "requires gateway"),
        ("network.queue", "reserved", "require mixed"),
        ("memory.check", True, "custom heap"),
        ("memory.reclaim", "keep-one", "requires slab"),
        ("resources.memory_budget", "9MiB", "memory_budget"),
        ("devices.uart", "uart0", "devices.uart"),
        ("devices.network", "ne2000", "devices.network"),
        ("scheduler.partition", "parity", "multilevel"),
    ]:
        reject(key, lambda: resolve(serialize({**plain, key: val})), why)
    for raw, token in [
        ('[scheduler]\npolicy="round-robin"\nquantum=2', "quantum"),
        ('[devices]\nuart="uart0"\nuart="uart0"', "overwrite"),
        ('[scheduler]\npolicy="multilevel"\n[scheduler.events]\nexit="oldest"', "conflict"),
    ]:
        reject(
            token, lambda: resolve((ROOT / "examples/base.toml").read_text() + "\n" + raw), token
        )
    reject(
        "cycle",
        lambda: dependencies({"a", "b"}, {"a": {"requires": ["b"]}, "b": {"requires": ["a"]}}),
        "cycle",
    )
    for resource in ("uart0", "global-heap"):
        reject(
            resource,
            lambda: dependencies({"a", "b"}, dict.fromkeys(("a", "b"), {"resources": [resource]})),
            "claimed",
        )


def type_tests(tmp):
    arch = next(
        s.split(": ")[1].split("-")[0]
        for s in subprocess.check_output(["rustc", "-vV"], text=True).splitlines()
        if s.startswith("host:")
    )
    args = ["rustc", "--edition=2024", "-L", tmp, "--out-dir", tmp, "--crate-type=lib"]
    for name in ("api", "components", "apps"):
        crate = "iot_" + name
        subprocess.run(
            args + ["--crate-name", crate, ROOT / ("applications/compat.rs" if name=="apps" else f"crates/{name}/src/lib.rs")], check=True
        )
        args += ["--extern", f"{crate}={tmp}/lib{crate}.rlib"]
    host = tmp / "host.rs"
    host.write_text(
        "#![forbid(unsafe_code)]\n#![allow(dead_code)]\n"
        + "".join(
            f'#[path="{ROOT.as_posix()}/runtime/{layer}/{name}.rs"] mod {name};\n'
            for name,layer in (("assembly","core"),("contract","core"),("recipe","image"))
        )
    )
    (tmp / "target").mkdir(exist_ok=True)
    source = rust(migrate("gateway", arch))
    for code, error in [
        (source, None),
        (source.replace("crate::assembly::queues::Packed<N>", "()"), "QueueStore"),
        (source.replace('!cfg!(feature = "ring")', 'cfg!(feature = "ring")'), "profile mismatch"),
    ]:
        (tmp / "target/iot-profile.rs").write_text(code)
        result = subprocess.run(
            args + [host, "--cfg", 'feature="gateway"', "--cfg", 'feature="assembled"'],
            env={**os.environ, "CARGO_MANIFEST_DIR": str(tmp)},
            capture_output=True,
            text=True,
        )
        if error:
            assert result.returncode and error in result.stderr, result.stderr
            print("REJECT rustc", error)
        else:
            assert not result.returncode, result.stderr
            print("PASS rustc generated gateway")


with tempfile.TemporaryDirectory() as tmp:
    config_tests(Path(tmp))
    type_tests(Path(tmp))
