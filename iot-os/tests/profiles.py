# SPDX-License-Identifier: MPL-2.0
"""Verify generated recipes against rustc inputs and cargo fingerprints."""
import gzip
import hashlib
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from assembly import command, resolve, rust, serialize

if not __debug__:
    raise SystemExit("run without -O")


def audit(project, arch, dest, composed=None):
    target = project / "target"
    roots = [target] + ([composed / "target"] if composed else [])
    built = set()
    for path in (p for root in roots for p in root.glob("*/debug/**/lib-aster_iot.json")):
        flags = set(json.loads(json.loads(path.read_text())["features"]))
        if "assembled" in flags:
            flags.remove("assembled")
            if path.parent.name == "fingerprint":
                dep = path.parents[1] / "out" / ("aster_iot-" + path.parents[1].name + ".d")
            else:
                dep = (
                    path.parents[2]
                    / "deps"
                    / (path.parent.name.replace("aster-iot", "aster_iot") + ".d")
                )
            assert "target/iot-profile.rs" in dep.read_text(), dep
            built.add(tuple(sorted(flags)))
    recipes = set()
    with (dest / "profiles.jsonl").open("w") as out:
        profiles = {p.name: p for root in roots for p in (root / "profiles").iterdir()}
        for folder in sorted(profiles.values(), key=lambda p: p.name):
            raw = (folder / "system.toml").read_text()
            d, flags, graph = plan = resolve(raw)
            assert raw == serialize(d) and d["system.platform"] == arch
            code = (folder / "recipe.rs").read_text()
            assert code == rust(plan)
            info = json.loads((folder / "plan.json").read_text())
            assert info["features"] == flags and info["command"] == command(plan)
            assert tuple(flags) in built
            recipes.add(tuple(flags))
            out.write(
                json.dumps(
                    dict(
                        config=d, flags=flags, rust_sha256=hashlib.sha256(code.encode()).hexdigest()
                    ),
                    sort_keys=True,
                )
                + "\n"
            )
    assert recipes == built and len(built) == 73, (len(recipes), len(built))
    print(arch, len(built), "matched TOML, Rust, dep-info and Cargo features")
    modules = ("gateway", "events", "serial", "heap", "net", "levels", "buddy")
    with (dest / "symbols.txt").open("w") as out:
        files = sorted((target / "pre").glob("*.symbols.gz"))
        assert len(files) == 26
        for path in files:
            name = path.name.split(".")[0]
            with gzip.open(path, "rt") as f:
                text = f.read()
            present = {m for m in modules if "aster_iot::" + m + "::" in text}
            expect = set()
            if "gateway" in name:
                expect.update(("gateway", "serial"))
            if "actuator" in name or "monitor" in name:
                expect.update(("events", "serial"))
            if name.split("-")[-1] in (
                "pages",
                "slab",
                "cache",
                "spread",
                "small",
                "plain",
                "heap",
            ):
                expect.add("heap")
            assert present == expect, (arch, name, present, expect)
            print(name, *sorted(present), file=out)


if __name__ == "__main__":
    audit(
        Path(sys.argv[1]),
        sys.argv[2],
        Path(sys.argv[3]),
        Path(sys.argv[4]) if len(sys.argv) == 5 else None,
    )
