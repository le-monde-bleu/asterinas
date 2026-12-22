# SPDX-License-Identifier: MPL-2.0
"""A genuine target compiler failure after a working product build."""
import os
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))
import shutil
import subprocess
import sys
import tempfile

assert __debug__
root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
import extensions as sdk
from assembly import command

arch = sys.argv[1]
assert arch in ("riscv64", "aarch64", "x86_64")
sdk.environment()
os.environ.update(IOT_ARCH=arch, OSDK_LOCAL_DEV="1", OSTD_TASK_STACK_SIZE_IN_PAGES="128",
                  CARGO_INCREMENTAL="0", CARGO_PROFILE_DEV_DEBUG="0", CARGO_BUILD_JOBS="3")
p = Path(arch).resolve()
with tempfile.TemporaryDirectory() as t:
    app = Path(t).resolve() / "window"
    shutil.copytree(root / "applications/window", app, ignore=shutil.ignore_patterns("target"))
    cfg = app / "system.toml"
    cfg.write_text(cfg.read_text().replace("riscv64", arch))
    manifest = app / "app.toml"
    manifest.write_text(manifest.read_text().replace("state_bytes = 64", "state_bytes = 0"))
    snap = sdk.inspect(cfg)
    sdk.assemble(p, snap)
    result = subprocess.run(command(snap[1]), cwd=p, text=True, capture_output=True)
    log = result.stdout + result.stderr
    assert result.returncode and "error[E0080]" in log and "size_of" in log, log[-1600:]
    d = p.parent / "records" / arch
    (d / "state.txt").write_text(log[log.index("error[E0080]"):][:800].rstrip()+"\n")
    print("BLOCK", arch, "application state_bytes = 0")
