# SPDX-License-Identifier: MPL-2.0
"""Serial OS builds in disposable, trusted workspaces. Never trust a client cache."""
import csv
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

assert __debug__


def measure(root, arch, directory, dest):
    sys.path.insert(0, str(root / "tools"))
    import extensions as sdk

    sdk.environment()
    os.environ.update(IOT_ARCH=arch, CARGO_BUILD_JOBS="2")
    app = directory / "app"
    shutil.copytree(
        root / "applications/window", app, ignore=shutil.ignore_patterns("target")
    )
    project = directory / "kernel"
    lock = project / sdk.project.BOOT / "Cargo.lock"
    lock.parent.mkdir(parents=True)
    shutil.copyfile(
        Path(__file__).resolve().parents[2]
        / "results/p13/developer"
        / arch
        / "temperature/boot.lock",
        lock,
    )
    rows = []
    for mode, name in (("cold", "fifo"), ("reuse", "bitmap")):
        path = app / (name + ".toml")
        path.write_text(path.read_text().replace('"riscv64"', json.dumps(arch)))
        snapshot = sdk.inspect(path, root / "critical/approval.json")
        profile = sdk.assemble(project, snapshot)
        start = time.monotonic_ns()
        sdk.project.build(project, snapshot[1], profile, isolated=True)
        duration = time.monotonic_ns() - start
        sdk.fingerprints(project)
        size = json.loads((project / "size.json").read_text())
        assert size["slack"] >= 0
        rows.append(
            [
                arch,
                mode,
                name,
                snapshot[1].document["id"],
                size["elf_sha256"],
                size["iot_image"],
                duration,
            ]
        )
    dest.write_text(json.dumps(rows))


if sys.argv[1] == "--worker":
    measure(Path(sys.argv[2]), sys.argv[3], Path(sys.argv[4]), Path(sys.argv[5]))
else:
    a, b, out = map(lambda s: Path(s).resolve(), sys.argv[1:])
    with (out / "build-cache.csv").open("w", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow("arch mode config plan elf bytes r5_ns r6_ns".split())
        for i, arch in enumerate(("riscv64", "aarch64", "x86_64")):
            runs = {}
            # Keep paths identical across the pair without sharing the build cache.
            with tempfile.TemporaryDirectory() as outer:
                tmp = Path(outer) / "work"
                for root in (b, a) if i % 2 else (a, b):
                    tmp.mkdir()
                    dest = Path(tmp) / "results.json"
                    subprocess.run(
                        [
                            sys.executable,
                            "-B",
                            __file__,
                            "--worker",
                            root,
                            arch,
                            tmp,
                            dest,
                        ],
                        check=True,
                    )
                    runs[root] = json.loads(dest.read_text())
                    tmp.rename(Path(outer) / f"saved-{len(runs)}")
            for old, new in zip(runs[a], runs[b], strict=True):
                assert old[:-1] == new[:-1], (old, new)
                writer.writerow([*old, new[-1]])
            f.flush()
            print("CACHE_OK", arch, flush=True)
