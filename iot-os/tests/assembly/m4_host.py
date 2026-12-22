# SPDX-License-Identifier: MPL-2.0
"""Exercise the public entrance and deployment boundary in isolated copies."""
import json, shutil, sys, subprocess, tempfile, tomllib
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))

assert __debug__
root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
import extensions as sdk
from assembly import rust


def reject(label, expected, review):
    try:
        sdk.inspect(cfg, review)
    except ValueError as e:
        assert expected in str(e), (label, e)
        print("BLOCK", label, str(e))
    else:
        raise AssertionError(label)


with tempfile.TemporaryDirectory() as td:
    tmp = Path(td).resolve()
    package = tmp / "approved"
    from library import export_review

    export_review(root, package)
    app = tmp / "app"
    shutil.copytree(
        root / "applications/window", app, ignore=shutil.ignore_patterns("target")
    )
    approval = package / "approval.json"
    cfg = app / "fifo.toml"
    old = cfg.read_text()
    reject("missing review", "--review", None)
    shutil.copy(approval, app / "local.json")
    reject("self approval", "outside", app / "local.json")
    for index, (suffix, diagnostic) in enumerate(
        [
            ("trusted=true", "unknown"),
            ('unknown="custom"', "unknown"),
            ("", "queue conflict"),
            ("", "wrong contract"),
            ("", "deadlines"),
            ("", "quantum"),
            ("", "missing"),
        ]
    ):
        text = old
        if index == 2:
            text = text.replace("rt.fifo", "rt.edf")
        if index == 3:
            text = text.replace("rt.split", "rt.tiered")
        if index == 4:
            text = text.replace("[7, 10]", "[1, 10]")
        if index == 5:
            text = text.replace("quantum = 0", "quantum = true")
        if index == 6:
            text = text.replace("rt.fifo", "rt.missing")
        cfg.write_text(text + "\n" + suffix + "\n")
        reject("conflict-" + str(index), diagnostic, approval)
    cfg.write_text(old)
    for rel, extra, expected in [
        ("fifo/src/lib.rs", "\n// unapproved", "digest"),
        ("fifo/Cargo.toml", '\nostd = "0.19"', "forbidden"),
        ("fifo/component.toml", "\ntrusted=true", "contract"),
    ]:
        f = package / rel
        before = f.read_text()
        f.write_text(before + extra)
        reject(rel, expected, approval)
        f.write_text(before)
    manifest = approval.read_text()
    data = json.loads(manifest)
    data["targets"] = ["x86_64"]
    approval.write_text(json.dumps(data))
    reject("wrong architecture", "target", approval)
    approval.write_text(manifest)
    f = package / "split/build.rs"
    f.write_text("fn main(){}")
    reject("build script", "unexpected build input", approval)
    f.unlink()
    for case in ("fifo", "bitmap", "edf"):
        cfg = app / (case + ".toml")
        cmd = [sys.executable, "-B", root / "tools/iot-build"]
        for action in ("check", "graph", "generate"):
            value = subprocess.check_output(
                [*cmd, action, cfg, "--review", approval], text=True
            )
        target = Path(value.strip())
        closure = tomllib.loads((target / "Cargo.toml").read_text())["dependencies"]
        assert ("ext-rt-edf" in closure) == (case == "edf")
        assert ("ext-rt-fifo" in closure) == (case != "edf")
        assert ("ext-rt-bitmap" in closure) == (case == "bitmap")
        assert ("ext-rt-ring" in closure) == (case == "fifo")
        assert (target / "target/iot-profile.rs").read_text() == rust(
            sdk.inspect(cfg, approval)[1]
        )
        print("PASS generate", case, sorted(closure))
print("PASS M4 HOST")
