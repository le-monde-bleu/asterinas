# SPDX-License-Identifier: MPL-2.0
"""Run identical v2 input and a client-provided event handler on three snapshots."""
import sys, os, tempfile, shutil, json, time, subprocess
from pathlib import Path

assert __debug__
arch, revision = sys.argv[1:3]
frame = Path(os.environ["M7_ROOT"]).resolve().parent
current = frame / "frozen"
root = frame / revision
kit = Path(__file__).resolve().parent
if not (kit / "stats.rs").exists():
    kit = kit.parents[1] / "sdk/examples/m7"
sys.path[:0] = [
    str(root / "tools"),
    str(frame / "p13/developer/p13"),
    str(current / "tests"),
]
from create import create
import extensions as sdk
from m2_public import run

sdk.environment()
os.environ.update(IOT_ARCH=arch, IOT_ARM_ICOUNT="1", CARGO_BUILD_JOBS="2")
p = Path(arch).resolve()
d = frame / "records" / "epoch" / arch / revision
d.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory() as tmp:
    app = Path(tmp).resolve() / "rolling"
    cfg = app / "system.toml"
    create(root / "tools/iot-build", app, arch, "temperature")
    shutil.copyfile(kit / "stats.rs", app / "app/src/lib.rs")
    shutil.copyfile(kit / "identity.rs", app / "components/my_events/src/lib.rs")
    text = cfg.read_text().replace("[execution]", '[execution]\nhandler = "my_events"')
    cfg.write_text(text)
    snap = sdk.inspect(cfg)
    profile = sdk.assemble(p, snap)
    shutil.copyfile(cfg, d / "system.toml")
    shutil.copyfile(profile / "recipe.rs", d / "recipe.rs")
    shutil.copyfile(profile / "plan.json", d / "plan.json")
lock = p / sdk.project.BOOT / "Cargo.lock"
# The generated OSDK manifest enumerates every feature of the preceding tree.
# Preserve it for diagnosis, then let this revision generate its own boot crate.
if (lock.parent / "Cargo.toml").exists():
    lock.parent.rename(
        p / "target" / ("prior-" + revision + "-" + str(time.monotonic_ns()))
    )
lock.parent.mkdir(exist_ok=True, parents=True)
lock.write_text(
    (current / "results/p13/developer" / arch / "temperature/boot.lock").read_text()
)
os.environ.update(
    OSDK_LOCAL_DEV="1",
    OSTD_TASK_STACK_SIZE_IN_PAGES="128",
    CARGO_INCREMENTAL="0",
    CARGO_PROFILE_DEV_DEBUG="0",
)
(p / sdk.project.STAGE).unlink(missing_ok=True)
subprocess.run(sdk.project.command(snap[1]), cwd=p, check=True)
(lock.parent / "src/main.rs").touch()
start = time.monotonic_ns()
image = sdk.project.build(p, snap[1], profile, isolated=True)
(d / "build_ns.txt").write_text(str(time.monotonic_ns() - start))
sdk.fingerprints(p)
for f in ["clients", "extensions", "size", "inputs"]:
    shutil.copyfile(p / (f + ".json"), d / (f + ".json"))
run(image, "temperature", arch, d, {"expected": [29, 29, 86, 71]})
print("EPOCH_OK", arch, revision, flush=True)
