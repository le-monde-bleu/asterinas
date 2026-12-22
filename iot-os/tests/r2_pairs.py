# SPDX-License-Identifier: MPL-2.0
"""Drive the unmodified R1 SDK and R2 SDK in different interpreters."""
import csv
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

assert __debug__


def digest(data):
    return hashlib.sha256(data).hexdigest()


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def worker(root, output):
    os.environ["M7_ROOT"] = str(root)
    sys.path[:0] = [str(root / s) for s in ("tools", "tests", "developer/m7")]
    from fixture import deploy, matrix, project
    import extensions as sdk
    from m6_fixture import cases, fixture
    from assembly import migrate, command, rust

    rows = {}

    def run(tag, cfg, review, work, probes=()):
        snap = sdk.inspect(cfg, review)
        if probes:
            if hasattr(sdk, "instrument"):
                snap = sdk.instrument(snap, *probes)
            else:
                snap[1][1].extend(probes)
                snap[1][1].sort()
        target = work / "kernel"
        profile = sdk.assemble(target, snap)
        doc = json.loads((profile / "plan.json").read_text())
        if "schema" in doc:
            assert doc == snap[1].document
        check = {k: doc[k] for k in ("features", "graph", "command")}
        check["configuration"] = snap[0]
        check["bindings"] = getattr(snap[1][2], "demand", None)
        check["source_hashes"] = {k: digest(v.encode()) for k, v in snap[2].items()}
        check["recipe"] = digest((profile / "recipe.rs").read_bytes())
        for key in ("Cargo.toml", "Cargo.lock", "budget.ld"):
            # OSTD is a sibling of each SDK, so the actual absolute paths agree.
            raw = (target / key).read_bytes()
            if "--r4" in sys.argv and key == "Cargo.toml":
                import tomllib

                cargo = tomllib.loads(raw.decode())
                deps = cargo["dependencies"]["iot-apps"]
                worker = "port.Datagram" in doc["graph"]
                if "features" in deps:
                    selected = deps.pop("features")
                    assert selected == ["selected"], (tag, selected)
                    if worker:
                        features = cargo["features"]
                        assert features.pop("datagram-worker") == []
                        assert features["udp"] == ["datagram-worker"]
                        features["udp"] = []
                check[key] = digest(canonical(cargo))
            else:
                check[key] = digest(raw)
        rows[tag] = {k: digest(canonical(v)) for k, v in check.items()}

    for arch in ("x86_64", "aarch64", "riscv64"):
        for name, model, choices, meter in matrix():
            with tempfile.TemporaryDirectory() as tmp:
                work = Path(tmp).resolve()
                review = deploy(work / "authority")
                cfg, _, _ = project(work / "client", arch, name, model, choices)
                flags = (["m7-meter"] if meter else []) + (
                    ["module-probe"] if model == "svc" else []
                )
                run(f"{arch}/m7/{name}", cfg, review, work, flags)
        for name in cases:
            with tempfile.TemporaryDirectory() as tmp:
                work = Path(tmp).resolve()
                cfg, _ = fixture(work / "client", name, arch)
                run(f"{arch}/m6/{name}", cfg, root / "critical/approval.json", work)
        for flags in ("", "monitor", "actuator", "gateway", "udp"):
            plan = migrate(flags, arch)
            rows[f"{arch}/matrix/{flags or 'base'}"] = {
                "plan": digest(canonical(list(plan))),
                "command": digest(canonical(command(plan))),
                "recipe": digest(rust(plan).encode()),
            }
    for cfg in sorted((root / "applications").glob("*/*.toml")):
        if cfg.name in ("app.toml", "Cargo.toml"):
            continue
        with tempfile.TemporaryDirectory() as tmp:
            run(
                "application/" + cfg.parent.name + "/" + cfg.name,
                cfg,
                root / "critical/approval.json",
                Path(tmp),
            )
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp).resolve()
        sdk.new(work / "customer")
        run("sdk/starter", work / "customer/system.toml", None, work)
    output.write_text(json.dumps(rows, sort_keys=True, indent=2) + "\n")


if sys.argv[1] == "--worker":
    worker(Path(sys.argv[2]).resolve(), Path(sys.argv[3]))
else:
    out = Path(sys.argv[3]).resolve()
    out.mkdir(exist_ok=True, parents=True)
    samples = []
    versions = ("r2", "r3") if "--r3" in sys.argv else ("r1", "r2")
    if "--r4" in sys.argv:
        versions = ("r3", "r4")
    if "--r5" in sys.argv:
        versions = ("r4", "r5")
    if "--r6" in sys.argv:
        versions = ("r5", "r6")
    for name, root in zip(versions, sys.argv[1:3]):
        dest = out / (name + "-generated.json")
        subprocess.run(
            [sys.executable, "-B", __file__, "--worker", root, dest, *sys.argv[4:]],
            check=True,
        )
        samples.append(json.loads(dest.read_text()))
    a, b = samples
    assert a.keys() == b.keys()
    for key in a:
        assert a[key] == b[key], (key, [k for k in a[key] if a[key][k] != b[key][k]])
    print("PASS isolated", "/".join(versions), "generator comparisons", len(a))
