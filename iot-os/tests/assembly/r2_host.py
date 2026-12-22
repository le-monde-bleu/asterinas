# SPDX-License-Identifier: MPL-2.0
"""One immutable plan per request. Reject drift before invoking the build tools."""
import copy
import json
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))
import shutil
import subprocess
import sys
import tempfile
from unittest.mock import patch

root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
import extensions as sdk
from assembly import command, migrate, rust
from assembler.plan import Plan, canonical, sha

assert __debug__
review = root / "critical/approval.json"
tool = root / "tools/iot-build"


def block(reason, action):
    try:
        action()
    except ValueError as e:
        assert reason in str(e), (reason, str(e))
        print("BLOCK", e)
    else:
        raise AssertionError(reason)


def cli(action, path):
    return subprocess.check_output(
        [sys.executable, "-B", tool, action, path, "--review", review], text=True
    )


def verify(plan):
    assert isinstance(plan, Plan)
    data = plan.document
    assert data["schema"] == 1
    assert data.pop("id") == sha(canonical(data))
    assert sha(rust(plan)) == data["recipe_sha256"]
    assert command(plan) == data["command"]
    assert {k: sha(v) for k, v in plan.sources} == data["clients"]
    assert all(not value.startswith("/") for value in data["inputs"])
    old = plan.payload
    plan[1].append("wrong")
    plan[2].clear()
    data["configuration"].clear()
    assert old == plan.payload and plan[2] and "wrong" not in plan[1]


with tempfile.TemporaryDirectory(
    dir=sdk.export_path(Path(tempfile.gettempdir()))
) as td:
    tmp = Path(td).resolve()
    app = tmp / "customer"
    shutil.copytree(
        root / "applications/window", app, ignore=shutil.ignore_patterns("target")
    )
    config = app / "fifo.toml"
    second = tmp / "other"
    shutil.copytree(app, second)
    snap = sdk.inspect(config, review)
    plan = snap[1]
    verify(plan)
    assert plan.document["origin"] == "manifest-v2"
    assert plan.document["modules"]["scheduler"]["review"]["target"] == "riscv64"
    assert plan.payload == cli("plan", config) == cli("plan", second / config.name)
    assert set(cli("graph", config).splitlines()) == {
        " ".join([k, "->", *v]) for k, v in plan[2].items()
    }
    assert "features " + " ".join(plan[1]) in cli("check", config)
    exported = Path(cli("generate", config).strip())
    folder = exported / "target/profiles" / plan.document["id"]
    assert (folder / "plan.json").read_text() == plan.payload
    assert (folder / "recipe.rs").read_text() == plan.recipe
    assert str(tmp) not in plan.payload
    print("PASS public check graph plan generate, two independent roots")

    direct = tmp / "v2"
    sdk.new(direct)
    explicit = sdk.inspect(direct / "system.toml")[1]
    verify(explicit)
    assert explicit.document["origin"] == "explicit-v2"
    board = sdk.inspect(root / "applications/monitor/system.toml")[1]
    verify(board)
    assert board.document["origin"] == "legacy-v1"
    legacy = migrate("monitor", "x86_64")
    verify(legacy)
    assert legacy.document["origin"] == "matrix"
    print("PASS v1, v2, manifest, feature compatibility")

    probe = plan.with_probes("module-probe")
    verify(probe)
    assert plan.document["id"] != probe.document["id"]
    block("invalid probe", lambda: plan.with_probes("mem-abort"))
    block("invalid probe", lambda: plan.with_probes("gateway"))
    block("meter dependencies", lambda: plan.with_probes("m7-meter"))
    bad = copy.deepcopy(snap)
    bad[2]["app"] += "// mutation"
    block("snapshot drift", lambda: sdk.assemble(tmp / "bad", bad))
    after = app / "app/src/lib.rs"
    after.write_text(after.read_text() + "\n// changed after resolution\n")
    changed = sdk.inspect(config, review)
    assert changed[1].document["id"] != plan.document["id"]
    target = sdk.export_path(tmp / "generated")
    # Emission cannot call a resolver again or re-read client-controlled sources.
    with patch.object(sdk, "inspect", side_effect=AssertionError), patch.object(
        sdk, "read", side_effect=AssertionError
    ):
        profile = sdk.assemble(target, snap)
    client = target / "crates/ext-app/src/plugin.rs"
    assert (
        client.read_text() == snap[2]["app"] and client.read_text() != after.read_text()
    )
    for path, reason in [
        (profile / "plan.json", "plan drift"),
        (profile / "recipe.rs", "recipe drift"),
        (target / "target/iot-profile.rs", "recipe drift"),
        (target / "system.toml", "configuration drift"),
        (target / "bindings.json", "binding drift"),
        (target / "Cargo.toml", "staged input drift"),
        (target / "Cargo.lock", "staged input drift"),
        (target / "budget.ld", "staged input drift"),
        (target / "contracts/app/context.rs", "staged input drift"),
        (target / "components/memory/policies/scan.rs", "staged input drift"),
        (client, "staged source drift"),
        (target / "crates/ext-rt-fifo/src/lib.rs", "staged source drift"),
    ]:
        before = path.read_bytes()
        path.write_text("{}")
        with patch.object(subprocess, "run", side_effect=AssertionError):
            block(reason, lambda: sdk.project.build(target, plan, profile))
        path.write_bytes(before)
    stale = target / sdk.project.BOOT
    stale.mkdir(parents=True)
    (stale / "Cargo.toml").write_text("stale")
    sdk.assemble(target, changed)
    assert not stale.exists()
    assert (
        next((target / "target").glob("prior-boot-*/boot/Cargo.toml")).read_text()
        == "stale"
    )
    print(
        "PASS pre-build drift checks, immutable source snapshot, boot manifest rotation"
    )
print("R2_HOST_OK")
