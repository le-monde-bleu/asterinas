# SPDX-License-Identifier: MPL-2.0
"""Harness only. Developer projects call the public command in create.py."""
import tomllib
import sys, os, time, json, subprocess, shutil, hashlib, tempfile
from pathlib import Path
from create import create, PROFILES

arch, folder, frame = sys.argv[1:4]
root = Path(frame).resolve()
out = Path(folder).resolve()
out.mkdir(exist_ok=True)
tool = root / "tools/iot-build"
sys.path[:0] = [str(root / "tools"), str(root)]
import extensions as sdk
from assembly import command

sdk.environment()
os.environ["CARGO_BUILD_JOBS"] = "3"
os.environ.update(
    IOT_ARCH=arch,
    IOT_ARM_ICOUNT="1",
    CARGO_INCREMENTAL="0",
    CARGO_PROFILE_DEV_DEBUG="0",
    OSDK_LOCAL_DEV="1",
    OSTD_TASK_STACK_SIZE_IN_PAGES="128",
)
import board
from time import perf_counter_ns as clock


def sha(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def digest():
    return {str(p.relative_to(root)): sha(p) for p in sorted(root.rglob("*")) if p.is_file()}


def generate(case, kernel):
    rec = out / case
    rec.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        cfg = create(tool, Path(tmp) / case, arch, case)
        start = clock()
        snapshot = sdk.inspect(cfg)
        profile = sdk.assemble(kernel, snapshot)
        elapsed = clock() - start
        (rec / "generation-ns.txt").write_text(str(elapsed) + "\n")
        shutil.copyfile(cfg, rec / "system.toml")
        for f in ("recipe.rs", "plan.json"):
            shutil.copyfile(profile / f, rec / f)
        shutil.copyfile(kernel / "extensions.json", rec / "extensions.json")
        return snapshot[1], profile


def compare_lock(seed, actual, case):
    old = tomllib.loads(seed.read_text())
    new = tomllib.loads(actual.read_text())
    if case == "custom":
        (pkg,) = (item for item in new["package"] if item["name"] == "ext-memory")
        assert pkg == dict(name="ext-memory", version="0.1.0", dependencies=["iot-api"])
        new["package"].remove(pkg)
        (kernel,) = (item for item in new["package"] if item["name"] == "aster-iot")
        kernel["dependencies"].remove("ext-memory")
    assert old == new, (case, "unexpected change in lock")


def stage(kernel, case):
    rec = out / case
    plan, profile = generate(case, kernel)
    if case in ("S6", "custom"):
        assert not (kernel / "target/osdk").exists()
        boot = kernel / sdk.project.BOOT
        boot.mkdir(parents=True)
        seed = out / "base.lock"
        selected = out / "memory.lock" if case == "custom" else seed
        compare_lock(seed, selected, case)
        (boot / "Cargo.lock").write_bytes(selected.read_bytes().replace(b"\r\n", b"\n"))
        (rec / "build-ns.txt").write_text("")
        for mode in ("cold", "cached"):
            # Same configuration in both timed runs. Preserve a cached stage.
            print("TIMING", arch, case, mode, os.getloadavg(), time.time(), flush=True)
            start = clock()
            subprocess.run(command(plan), cwd=kernel, check=True)
            with (rec / "build-ns.txt").open("a") as f:
                f.write(f"{mode} {clock()-start}\n")
            compare_lock(seed, boot / "Cargo.lock", case)
            assert selected.read_text() == (boot / "Cargo.lock").read_text()
        # A cache hit may not regenerate the ARM staging ELF removed by build().
        # Re-link outside the timed pair, leaving all input bytes intact.
        (boot / "src/main.rs").touch()
    image = sdk.project.build(kernel, plan, profile, isolated=True)
    sdk.fingerprints(kernel)
    for f in ("size.json", "clients.json"):
        shutil.copyfile(kernel / f, rec / f)
    shutil.copyfile(profile / "boot.lock", rec / "boot.lock")
    obj = (
        kernel
        / {
            "x86_64": sdk.project.BUNDLE,
            "aarch64": sdk.project.STAGE,
            "riscv64": sdk.project.BUNDLE.with_suffix(".elf"),
        }[arch]
    )
    symbols = subprocess.check_output(["nm", "-C", obj], text=True)
    with (rec / "symbols.txt").open("w") as f:
        for line in symbols.splitlines():
            if any(
                s in line
                for s in [
                    "ext_",
                    "aster_iot::net::",
                    "aster_iot::gateway::",
                    "aster_iot::events::",
                    "aster_iot::runtime::",
                    "aster_iot::heap::",
                ]
            ):
                print(line, file=f)
    shutil.copyfile(image, rec / ("kernel" + board.EXT))
    print("BUILT", arch, case, flush=True)


before = digest()
(out / "before.json").write_text(json.dumps(before, sort_keys=True))
assert not os.access(root, os.W_OK), "read-only tree required"
try:
    if "--warm" in sys.argv:
        for c in sys.argv[6:]:
            stage(Path(sys.argv[5]).resolve(), c)
    for p in [] if "--warm" in sys.argv else sys.argv[4:] or ["S6", "custom"]:
        with tempfile.TemporaryDirectory(dir=out) as tmp:
            kernel = Path(tmp)
            stage(kernel, p)
            if p == "custom":
                for case in [
                    "temperature",
                    "industry",
                    "extensions",
                    "standard",
                    "quantum",
                    "cooperative",
                    "S1",
                    "S2",
                    "S3",
                    "S4",
                    "S5",
                    "S7",
                    "S8",
                ]:
                    stage(kernel, case)
finally:
    after = digest()
    (out / "after.json").write_text(json.dumps(after, sort_keys=True))
    assert before == after
