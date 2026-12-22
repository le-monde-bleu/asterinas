# SPDX-License-Identifier: MPL-2.0
"""Guard the SDK export, compatibility paths and probe opt-in boundary."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from unittest.mock import patch

assert __debug__
root = Path(__file__).resolve().parents[2]
os.environ["M7_ROOT"] = str(root)
sys.path.insert(0, str(root / "tests/fixtures"))
from fixture import deploy, project, sdk

paths = json.loads((root / "tests/compat/r5-paths.json").read_text())
for previous, current in paths.items():
    assert (root / current).is_file(), current
    if previous.endswith(".py"):
        assert (root / previous).is_file(), previous


def run(script, *args):
    return subprocess.check_output(
        [sys.executable, "-B", root / script, *args], cwd=work
    )


with tempfile.TemporaryDirectory() as tmp:
    work = Path(tmp)
    sample = work / "sample"
    run("sdk/export.py", "--client-only", sample)
    assert [p.name for p in sample.glob("*.py")] == ["create.py"]
    tool = root / "tools/iot-build"
    for i, entry in enumerate([sample / "create.py", "developer/m7/create.py"]):
        app = work / str(i)
        run(entry, tool, app, "riscv64")
        plan = run(tool, "plan", app / "system.toml")
        if i == 0:
            expected = plan
        else:
            assert plan == expected
    print("PASS SDK export and legacy public CLI")

    cfg, _, _ = project(work / "app", "x86_64", "stats-time0", "stats", {})
    base = sdk.inspect(cfg, deploy(work / "review"))
    instrumented = sdk.instrument(base, "m7-meter")
    target = work / "kernel"
    meter = target / sdk.project.METER
    for snap, enabled in [(base, False), (instrumented, True), (base, False)]:
        profile = sdk.assemble(target, snap)
        sources = json.loads((target / "inputs.json").read_text())["sources"]
        assert meter.exists() == (sdk.project.METER in sources) == enabled
        if enabled:
            meter.write_text("// drift")
            with patch.object(subprocess, "run", side_effect=AssertionError):
                try:
                    sdk.project.build(target, snap[1], profile)
                except ValueError as e:
                    assert "staged input drift" in str(e), e
                else:
                    raise AssertionError("probe drift accepted")
    print("PASS meter off/on/off, drift blocked before build")
print("R5_LAYOUT_OK")
