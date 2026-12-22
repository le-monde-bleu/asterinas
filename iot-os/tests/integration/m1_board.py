# SPDX-License-Identifier: MPL-2.0
"""P13 compatibility, independent behaviour oracle and guard rejection."""
import json, os, shutil, subprocess, sys, tempfile
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))

root = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(root / "tools"), str(root / "developer/p13"), str(root)]
from create import create
import extensions as sdk
from assembly import command

arch, work = sys.argv[1:3]
assert __debug__ and arch in ("x86_64", "aarch64", "riscv64")
sdk.environment()
os.environ.update(IOT_ARCH=arch, IOT_ARM_ICOUNT="1", CARGO_BUILD_JOBS="3")
import board

p = Path(work).resolve()
out = Path(os.environ.get("IOT_M1_RECORDS", p.parent / "records")) / arch
out.mkdir(parents=True, exist_ok=True)
old = root / "results/p13/developer" / arch
expected = {
    "standard": ("EXT OUTPUT [6, 13]", "EXT ORDER 321 finalized=3"),
    "selector": ("EXT OUTPUT [6, 13]", "EXT ORDER 231 finalized=3"),
    "mapper": ("EXT OUTPUT [10, 17]", "EXT ORDER 321 finalized=3"),
    "extensions": ("EXT OUTPUT [10, 999]", "EXT ORDER 231 finalized=3"),
    "temperature": ("EXT OUTPUT [29, 1030, 3200, 2028]", "IOT EVENT count=4 period=3"),
    "starter": ("EXT OUTPUT [20, 34]", "EXT ORDER 123 finalized=3"),
    "denied": ("EXT REJECT sensor", "EXT OUTPUT [10, 24]"),
}


def test(case):
    rec = out / case
    rec.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as d:
        app = Path(d) / case
        if case in ("starter", "denied"):
            sdk.new(app)
            cfg = app / "system.toml"
            cfg.write_text(
                cfg.read_text()
                .replace('platform = "riscv64"', f'platform = "{arch}"')
                .replace(
                    "sensor = true",
                    "sensor = false" if case == "denied" else "sensor = true",
                )
            )
        elif case in ("selector", "mapper"):
            cfg = create(root / "tools/iot-build", app, arch, "standard")
            if case == "selector":
                cfg.write_text(
                    cfg.read_text().replace(
                        "[scheduler]",
                        '[scheduler]\nselector = "my_selector"\nhooks = "builtin"',
                    )
                )
            else:
                cfg.write_text(
                    cfg.read_text().replace(
                        "[execution]", '[execution]\nhandler = "my_events"'
                    )
                )
        else:
            cfg = create(root / "tools/iot-build", app, arch, case)
        snap = sdk.inspect(cfg)
        profile = sdk.assemble(p, snap)
        shutil.copyfile(cfg, rec / "system.toml")
    lock = p / sdk.project.BOOT / "Cargo.lock"
    lock.parent.mkdir(parents=True, exist_ok=True)
    if (old / case / "boot.lock").exists():
        lock.write_text((old / case / "boot.lock").read_text())
        from assembler.plan import legacy_view
        assert legacy_view(json.loads((profile / "plan.json").read_text())) == json.loads(
            (old / case / "plan.json").read_text()
        )
    image = sdk.project.build(p, snap[1], profile, isolated=True)
    sdk.fingerprints(p)
    if case in ("selector", "mapper"):
        graph = json.loads((profile / "plan.json").read_text())["graph"]
        baseline = json.loads((old / "standard/plan.json").read_text())["graph"]
        changed = {k for k in baseline if graph.get(k) != baseline[k]}
        assert changed == {
            "port.Selector" if case == "selector" else "port.Map"
        }, changed
    for file in ("size.json", "clients.json", "extensions.json"):
        shutil.copyfile(p / file, rec / file)
    for file in ("recipe.rs", "plan.json"):
        shutil.copyfile(profile / file, rec / file)
    if case not in expected:
        medium = rec / ("kernel" + board.EXT)
        shutil.copyfile(image, medium)
        try:
            with (rec / "replay.txt").open("w") as log:
                subprocess.run(
                    [
                        sys.executable,
                        "-B",
                        root / "developer/p13/replay.py",
                        arch,
                        out,
                        root,
                        case,
                    ],
                    stdout=log,
                    stderr=subprocess.STDOUT,
                    timeout=240,
                    check=True,
                )
        finally:
            medium.unlink()
        print("PASS", arch, case, flush=True)
        return snap[1]
    cmd = board.QEMU + ["-kernel" if board.PCI else "-cdrom", str(image)]
    result = subprocess.run(
        cmd, stdin=subprocess.DEVNULL, capture_output=True, timeout=240
    )
    (rec / "run.uart").write_bytes(result.stdout + result.stderr)
    log = result.stdout.decode(errors="replace")
    assert result.returncode == board.SUCCESS, log[-600:]
    for line in (*expected[case], "IOT SAFE pool=256 stale=reject", "IOT DONE"):
        assert line in log, (case, line, log[-600:])
    (rec / "qemu.json").write_text(
        json.dumps(
            dict(command=cmd, exit=result.returncode, expected=expected[case]), indent=2
        )
        + "\n"
    )
    print("PASS", arch, case, flush=True)
    return snap[1]


for case in sys.argv[3:] or expected:
    plan = test(case)
# Require a real type error in the same OSDK target, after a successful build.
guard = p / "runtime/platform/ostd/mod.rs"
before = guard.read_bytes()
try:
    guard.write_bytes(
        before
        + b"\nfn invalid() { fn send<T: Send>(_: T) {} send(ostd::irq::disable_local()); }\n"
    )
    run = subprocess.run(command(plan), cwd=p, text=True, capture_output=True)
    log = run.stdout + run.stderr
    assert (
        run.returncode
        and "E0277" in log
        and "DisabledLocalIrqGuard" in log
        and "Send" in log
    ), log[-1200:]
    (out / "guard.txt").write_text(
        log[log.index("error[E0277]") :][:1000].rstrip() + "\n"
    )
    print("BLOCK", arch, "IRQ guard Send", flush=True)
finally:
    guard.write_bytes(before)
