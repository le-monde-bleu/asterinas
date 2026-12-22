# SPDX-License-Identifier: MPL-2.0
"""Independent P12 developer projects, kernel builds and replay."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import extensions as sdk
from assembly import serialize, command, ROOT

if not __debug__:
    raise SystemExit("assertions required")


def replace(path, old, new):
    text = path.read_text()
    assert old in text, old
    path.write_text(text.replace(old, new))


def negatives(base):
    sdk.new(base)
    cfg = base / "system.toml"
    sdk.inspect(cfg)
    count = 0

    def invalid(rel, content, expected):
        nonlocal count
        p = base / rel
        before = p.read_text() if p.exists() else None
        p.write_text(content)
        try:
            sdk.inspect(cfg)
        except ValueError as err:
            assert expected in str(err), err
            print("BLOCK", rel, expected)
            count += 1
        else:
            raise AssertionError(rel)
        if before is not None:
            p.write_text(before)
        else:
            p.unlink()

    for target in ("app", "components/my_selector"):
        rel = target + "/Cargo.toml"
        for extra in [
            'ostd="0.19"',
            'hidden={package="ostd",version="0.19",optional=true}',
            "[target.'cfg(unix)'.dependencies]\nostd=\"0.19\"",
            '[build-dependencies]\nx="1"',
            "[lib]\nproc-macro=true",
            'x={git="https://invalid.invalid/x"}',
        ]:
            invalid(rel, (base / rel).read_text() + "\n" + extra, "unapproved manifest")
        invalid(target + "/build.rs", 'compile_error!("must not run");', "forbidden host")
    invalid(
        "api/Cargo.toml",
        (base / "api/Cargo.toml").read_text() + '\n[dependencies]\nostd="0.19"',
        "unapproved manifest",
    )
    invalid(
        "Cargo.toml",
        (base / "Cargo.toml").read_text() + '\n[patch.crates-io]\nx={path="app"}',
        "unapproved manifest",
    )
    invalid("Cargo.lock", "version=4", "unapproved manifest")
    (base / ".cargo").mkdir()
    invalid(".cargo/config.toml", '[build]\nrustflags=["-Aunsafe_code"]', "forbidden host")
    (base / ".cargo").rmdir()
    raw = cfg.read_text()
    for old, new, reason in [
        ('policy = "custom"', 'policy = "fifo"', "policy requires"),
        ("components/my_memory", "../memory", "expected components"),
        ('"my_events"', '"my_app"', "duplicate"),
        ("sensor = true", 'network = "ne2000"\nsensor = true', "unapproved settings"),
    ]:
        invalid("system.toml", raw.replace(old, new), reason)
    invalid(
        "components/my_events/component.toml",
        '[component]\nimplementation="malformed"',
        "contract mismatch",
    )
    os.environ.update(
        RUSTC_WRAPPER="not-a-compiler", RUSTFLAGS="--cap-lints=allow", CARGO_BUILD_RUSTFLAGS="bad"
    )
    sdk.environment()
    assert not any(k in os.environ for k in ("RUSTC_WRAPPER", "RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS"))
    print("PASS", count, "pre-Cargo rejections; compiler overrides removed")


def replay(arch, work):
    sdk.environment()
    os.environ.update(IOT_ARCH=arch, IOT_ARM_ICOUNT="1")
    sys.path.insert(0, str(ROOT))
    import board

    report = work / "report"
    report.mkdir(exist_ok=True)
    # Only this test harness reuses a trusted, per-architecture target.
    target = work / "kernel"
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=work) as tmp:
        for case in ("control", "event", "thread", "alternate", "invalid", "hooks", "cleanup"):
            if "--reject-only" in sys.argv and case != "cleanup":
                continue
            project = Path(tmp) / case
            sdk.new(project)
            path = project / "system.toml"
            replace(path, "riscv64", arch)

            def component(name):
                return project / "components" / ("my_" + name) / "src/lib.rs"

            app = project / "app/src/lib.rs"
            if case == "thread":
                replace(path, 'model = "event"', 'model = "thread"')
            if case == "alternate":
                replace(component("selector"), "min_by_key", "max_by_key")
                replace(component("selector"), "u8 = 3", "u8 = 1")
                replace(component("task"), "256 +", "512 +")
                replace(component("events"), "input + 1", "input + 2")
                replace(component("service"), "checked_mul(2)", "checked_mul(3)")
                replace(component("memory"), ".rev()", "")
                replace(component("memory"), "MAX: usize = 256", "MAX: usize = 2048")
                replace(component("memory"), "KEEP_ONE: bool = false", "KEEP_ONE: bool = true")
                replace(path, 'classes = "small"', 'classes = "standard"\nreclaim = "keep-one"')
            if case == "invalid":
                replace(path, "sensor = true", "sensor = false")
                replace(component("selector"), "index, _)| index", "index, _)| index + 999")
                replace(component("task"), "rank == u8::MAX", "rank == 2")
                replace(component("memory"), "view.fits(offset, layout)", "offset == 0")
                replace(component("events"), "used < capacity", "used <= capacity")
                replace(
                    app,
                    "self.0 += ctx.service(value).unwrap();",
                    "assert!(ctx.service(value).is_err());",
                )
                replace(
                    app,
                    "ctx.publish(self.0).unwrap();",
                    "for i in 0..5 { let ok=ctx.publish(i).is_ok(); assert_eq!(ok, self.0 < 4); self.0+=1; }",
                )
            if case == "hooks":
                replace(path, 'policy = "custom"', 'policy = "custom"\nhooks = "builtin"')
                replace(
                    component("selector"),
                    "impl SchedulerEventHandler",
                    "#[cfg(any())] impl SchedulerEventHandler",
                )
            if case == "cleanup":
                replace(
                    app,
                    "self.0 += ctx.service(value).unwrap();",
                    "assert!(ctx.service(u32::MAX).is_err()); self.0 += ctx.service(value).unwrap();",
                )
            snapshot = sdk.inspect(path)
            if "--reject-only" in sys.argv:
                os.environ.update(
                    OSDK_LOCAL_DEV="1",
                    OSTD_TASK_STACK_SIZE_IN_PAGES="128",
                    CARGO_INCREMENTAL="0",
                    CARGO_PROFILE_DEV_DEBUG="0",
                    PATH=str(ROOT.parent / "osdk/target/debug") + os.pathsep + os.environ["PATH"],
                )
                break
            values, plan, sources = snapshot
            if case == "control":
                plan = sdk.backend(values)
                profile = sdk.project.generate(target, plan)
            else:
                profile = sdk.assemble(target, snapshot)
            image = sdk.project.build(target, plan, profile, isolated=True)
            if case != "control":
                sdk.fingerprints(target)
                shutil.copyfile(target / "clients.json", report / (case + "-clients.json"))
            for file in ["size.json", "system.toml", "inputs.json"] + (
                [] if case == "control" else ["extensions.json"]
            ):
                shutil.copyfile(target / file, report / (case + "-" + file))
            shutil.copyfile(profile / "boot.lock", report / (case + ".lock"))
            result = subprocess.run(
                board.QEMU + ["-kernel" if board.PCI else "-cdrom", image],
                capture_output=True,
                timeout=150,
            )
            (report / (case + ".uart")).write_bytes(result.stdout)
            log = result.stdout.decode(errors="replace")
            assert result.returncode == board.SUCCESS and "IOT DONE" in log, log[-700:]
            if case == "control":
                assert "EXT " not in log
            else:
                expected = {
                    "event": [
                        "EXT MODEL event",
                        "EXT OUTPUT [20, 34]",
                        "EXT ORDER 123 finalized=3",
                        "EXT LABEL 257",
                        "offset=240 ok=true",
                    ],
                    "thread": [
                        "EXT MODEL thread",
                        "EXT OUTPUT [10, 14]",
                        "EXT ORDER 123 finalized=3",
                    ],
                    "alternate": [
                        "EXT LABEL 513",
                        "EXT OUTPUT [28, 52]",
                        "EXT ORDER 321 finalized=3",
                        "quantum=1",
                        "offset=16 ok=true",
                        "max=2048 spread=true cache=true",
                    ],
                    "invalid": [
                        "EXT REJECT selector",
                        "EXT REJECT sensor",
                        "EXT REJECT init rank=2",
                        "EXT OUTPUT [0, 1, 2, 3]",
                        "EXT ORDER 31 finalized=2",
                    ],
                    "hooks": ["EXT ORDER 123 finalized=3", "quantum=0", "EXT OUTPUT [20, 34]"],
                    "cleanup": ["EXT OUTPUT [20, 34]", "offset=240 ok=false", "offset=240 ok=true"],
                }
                for marker in expected[case]:
                    assert marker in log, (marker, log[-640:])
            print("PASS", arch, case, flush=True)
        compile_rejects(target, report, snapshot)


def compile_rejects(target, report, snapshot):
    values, plan, sources = snapshot
    rows = []
    for role, old, new, expected in [
        ("app", "#[derive(Default)]", "pub unsafe fn denied() {}\n#[derive(Default)]", "unsafe"),
        ("app", "self.0 = ctx.sample()", "ctx.yield_now(); self.0 = ctx.sample()", "yield_now"),
        ("app", "self.0 = ctx.sample()", "ctx.network(); self.0 = ctx.sample()", "network"),
        (
            "app",
            "self.0 = ctx.sample()",
            "let _ = ostd::cpu::num_cpus(); self.0 = ctx.sample()",
            "ostd",
        ),
        (
            "app",
            "self.0 = ctx.sample()",
            "let _ = aster_iot::now(); self.0 = ctx.sample()",
            "aster_iot",
        ),
        ("selector", "impl<T: Rank> Select", "#[cfg(any())] impl<T: Rank> Select", "Select"),
        ("memory", "MAX: usize = 256", "MAX: usize = 128", "E0080"),
        ("task", "struct Tag(u16);", "struct Tag(u16, *mut u8);", "cannot be sent between threads"),
    ]:
        assert old in sources[role]
        bad = {**sources, role: sources[role].replace(old, new)}
        if role == "task":
            bad[role] = bad[role].replace(
                "Tag(256 + u16::from(rank))", "Tag(256 + u16::from(rank),core::ptr::null_mut())"
            )
        # Stage the validated snapshot, then exercise rustc independently of
        # the assembler's earlier drift rejection in this disposable fixture.
        sdk.assemble(target, snapshot)
        (target / "crates" / ("ext-" + role) / "src/plugin.rs").write_text(bad[role])
        (target / sdk.project.STAGE).unlink(missing_ok=True)
        result = subprocess.run(
            command(plan), cwd=target, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True
        )
        errors = "\n".join(s for s in result.stdout.splitlines() if s.startswith("error"))
        assert result.returncode and expected in errors, (expected, result.stdout[-1600:])
        rows.append(
            f"BLOCK {role} {expected} " + next(s for s in errors.splitlines() if expected in s)
        )
        print(rows[-1], flush=True)
    (report / "negative.txt").write_text("\n".join(rows) + "\n")


if __name__ == "__main__":
    if sys.argv[1] == "host":
        with tempfile.TemporaryDirectory() as folder:
            negatives(Path(folder).resolve() / "outside")
    else:
        replay(sys.argv[1], Path(sys.argv[2]).resolve())
