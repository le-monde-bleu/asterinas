# SPDX-License-Identifier: MPL-2.0
import tempfile, sys, shutil, subprocess
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))

assert __debug__
root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
import extensions as sdk
from m6_fixture import fixture, cases, snapshot
from assembly import rust


def block(cfg, old, new, reason):
    original = cfg.read_text()
    assert old in original
    cfg.write_text(original.replace(old, new))
    try:
        sdk.inspect(cfg, review)
    except ValueError as e:
        assert reason in str(e), str(e)
        print("BLOCK", e)
    else:
        raise AssertionError(reason)
    finally:
        cfg.write_text(original)


review = root / "critical/approval.json"
before = snapshot()
with tempfile.TemporaryDirectory() as t:
    temp = Path(t).resolve()
    for case in cases:
        cfg, _ = fixture(temp / case, case, "riscv64")
        snap = sdk.inspect(cfg, review)
        source = rust(snap[1])
        if not case.endswith("-old"):
            assert "type Router" in source and "type Bundle" in source
            assert ("type Runner" in source) == (not case.startswith("svc"))
        if case == "temp-workers":
            block(cfg, "flow.workers", "client.missing", "ordinary local file")
            block(cfg, "flow.workers", "client.../x", "invalid executor")
            block(cfg, "flow.workers", "flow.dense", "incompatible")
            block(cfg, "[resources]", "[resources]\ntasks=2", "task budget")
            block(cfg, "[modules]", "[modules]\noperation=95", "scaled")
            block(
                cfg,
                "[modules]",
                '[modules]\noperation=95\nservices="flow.scaled"',
                "thread service",
            )
            block(
                cfg, "[modules]", '[modules]\ndispatcher="flow.basic"', "incompatible"
            )
            block(cfg, "[modules]", '[modules]\nservices="flow.dense"', "incompatible")
            block(cfg, "[modules]", "[modules]\noperation=257", "operation")
            block(cfg, '"sensor.read", ', "", "denied")
        if case == "svc-dense-basic":
            block(cfg, "[modules]", '[modules]\nexecutor="flow.workers"', "synchronous")
        if case == "udp-event":
            block(cfg, '"network.datagram"', "", "denied")
        if case == "temp-batch":
            generated = sdk.assemble(temp / "generated", snap)
            assert (
                "ext_flow_clientbatch::Plugin" in (generated / "recipe.rs").read_text()
            )
    if "--compile" in sys.argv:
        folder = temp / "generated/crates/ext-flow-clientbatch/src"
        path = folder / "lib.rs"
        assert path.read_text().startswith("#![no_std]\n#![forbid(unsafe_code)]")
        path.write_text(path.read_text() + "\nfn invalid(){unsafe{}}\n")
        x = subprocess.run(
            ["cargo", "check", "--locked", "--offline", "-p", "ext-flow-clientbatch"],
            cwd=temp / "generated",
            capture_output=True,
            text=True,
        )
        assert x.returncode and "usage of an `unsafe` block" in x.stderr, x.stderr[
            -800:
        ]
        print("BLOCK external unsafe")
assert before == snapshot()
print("PASS M6 HOST", len(cases))
