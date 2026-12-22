# SPDX-License-Identifier: MPL-2.0
"""Serial, rotating order. No compilation during the measurement pass."""
import sys
from pathlib import Path

here = Path(__file__).resolve().parent
if not (here / "fixture.py").is_file():
    sys.path.insert(0, str(here.parents[1] / "tests/fixtures"))
from fixture import *
from m2_public import run
from m6_fixture import peers
import time

assert __debug__
base = Path(sys.argv[1]).resolve()
for arch in sys.argv[2:] or ["x86_64", "aarch64", "riscv64"]:
    for i in range(10):
        # Shift treatment and alternate workload to balance first/last position.
        for j in range(5):
            for app in ["stats", "udp"] if i % 2 == 0 else ["udp", "stats"]:
                name = (
                    app
                    + ["-time0", "-time1", "-workers", "-lanes", "-slab"][(j + i) % 5]
                )
                d = base / "m7" / arch / name
                (img,) = d.glob("boot.*")
                sha = hashlib.sha256(img.read_bytes()).hexdigest()
                assert sha == json.loads((d / "size.json").read_text())["image_sha256"]
                rec = base / "rounds" / arch / str(i) / name
                if (
                    os.environ.get("M7_RESUME") == "1"
                    and (rec / "image.sha256").is_file()
                ):
                    assert (rec / "image.sha256").read_text() == sha
                    continue
                rec.mkdir(parents=True, exist_ok=False)
                print(
                    "START",
                    arch,
                    i,
                    name,
                    time.monotonic_ns(),
                    os.getloadavg(),
                    flush=True,
                )
                run(
                    img,
                    "temperature" if app == "stats" else "industrial-gateway",
                    arch,
                    rec,
                    json.loads((d / "vectors.json").read_text()),
                    peers=peers,
                    wall=True,
                )
                (rec / "image.sha256").write_text(sha)
                print("PASS RUN", arch, i, name, time.monotonic_ns(), flush=True)
print("PERF_OK")
