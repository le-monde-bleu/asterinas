# SPDX-License-Identifier: MPL-2.0
"""Independent client, deployment review, clean build and boot evidence."""
import sys
from pathlib import Path

here = Path(__file__).resolve().parent
if not (here / "fixture.py").is_file():
    sys.path.insert(0, str(here.parents[1] / "tests/fixtures"))
from fixture import *
import re, tempfile, time, subprocess
from m2_public import run
from m6_fixture import peers

assert __debug__
arch = sys.argv[1]
sdk.environment()
os.environ.update(IOT_ARCH=arch, IOT_ARM_ICOUNT="1", CARGO_BUILD_JOBS="2")
out = Path(os.environ.get("M7_OUT", "records/m7")).resolve() / arch
target = Path(arch).resolve()
target.mkdir(exist_ok=True)


def build(name, model, choices, meter):
    d = out / name
    d.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp).resolve()
        review = deploy(tmp / "approved")
        cfg, modules, v = project(tmp / "client", arch, name, model, choices)
        if name == "stats-public":
            other = tmp / "public"
            with (d / "cli.txt").open("w") as f:
                subprocess.run(
                    [
                        sys.executable,
                        "-B",
                        client / "create.py",
                        root / "tools/iot-build",
                        other,
                        arch,
                    ],
                    stdout=f,
                    check=True,
                )
            assert (other / "system.toml").read_text() == cfg.read_text()
            cfg = other / "system.toml"
        snap = sdk.inspect(cfg, review)
        flags = []
        if meter:
            flags.append("m7-meter")
        if model == "svc":
            flags.append("module-probe")
        if flags:
            snap = sdk.instrument(snap, *flags)
        profile = sdk.assemble(target, snap)
        if name == "stats-hand":
            # Handwritten type choices only. Keep the same authorization and layout guards.
            manual = (client / "manual.rs").read_text().splitlines()[1:]
            generated = (profile / "recipe.rs").read_text()
            bindings = [
                s for s in generated.splitlines() if s.startswith("pub(super) type ")
            ]
            assert manual == bindings, (manual, bindings)
            lines = iter(manual)
            text = "".join(
                (next(lines) + "\n") if l.startswith("pub(super) type ") else l
                for l in generated.splitlines(keepends=True)
            )
            assert text == generated
            (target / "target/iot-profile.rs").write_text(text)
            (d / "manual.rs").write_text((client / "manual.rs").read_text())
        for f in ["system.toml", "app.toml", "vectors.json"]:
            shutil.copyfile(cfg.parent / f, d / f)
        shutil.copyfile(review, d / "review.json")
        (d / "expected.json").write_text(json.dumps(modules, indent=2))
    lock = target / sdk.project.BOOT / "Cargo.lock"
    lock.parent.mkdir(exist_ok=True, parents=True)
    lock.write_text(
        (root / "results/p13/developer" / arch / "temperature/boot.lock").read_text()
    )
    start = time.monotonic_ns()
    image = sdk.project.build(target, snap[1], profile, isolated=True)
    (d / "build_ns.txt").write_text(str(time.monotonic_ns() - start))
    sdk.fingerprints(target)
    for f in ("bindings", "closure", "size", "clients", "inputs", "extensions"):
        shutil.copyfile(target / (f + ".json"), d / (f + ".json"))
    for f in ("recipe.rs", "plan.json"):
        shutil.copyfile(profile / f, d / f)
    elf = (
        target
        / {
            "x86_64": sdk.project.BUNDLE,
            "aarch64": sdk.project.STAGE,
            "riscv64": sdk.project.BUNDLE.with_suffix(".elf"),
        }[arch]
    )
    symbols = subprocess.check_output(["nm", "-C", elf], text=True)
    meter_symbols = sorted(s for s in symbols.splitlines() if "aster_iot::meter::" in s)
    assert bool(meter_symbols) == meter, (name, meter_symbols)
    assert (target / sdk.project.METER).is_file() == meter, name
    (d / "meter.json").write_text(json.dumps({"enabled": meter, "symbols": meter_symbols}, indent=2))
    (d / "symbols.txt").write_text(
        "\n".join(s for s in symbols.splitlines() if re.search("ext_(flow|rt|mem)_", s))
        + "\n"
    )
    if meter:
        shutil.copyfile(image, d / ("boot" + image.suffix))
    run(
        image,
        {"stats": "temperature", "udp": "industrial-gateway", "svc": "service"}[model],
        arch,
        d,
        v,
        peers=peers,
    )
    log = (d / "run.uart").read_bytes()
    if model == "svc":
        assert (
            b"M4 order=123" in log and log.count(b"EXT SERVICE offset=224 ok=true") == 2
        ), log[-680:]
    if modules and name != "stats-public":
        assert b"M4 live=1" in log and b"failed=0" in log
    if meter:
        assert b"M7 pages=" in log
    print("M7 PASS", arch, name, flush=True)


before = snapshot()
for case in matrix():
    if len(sys.argv) == 2 or case[0] in sys.argv[2:]:
        build(*case)
assert before == snapshot()
(out / "seal.json").write_text(json.dumps(before, indent=2, sort_keys=True))
print("SEALED", arch, len(before))
