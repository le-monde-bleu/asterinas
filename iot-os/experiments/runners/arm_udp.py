# SPDX-License-Identifier: MPL-2.0
"""Repeat one wall-clock guest without hiding any rejected attempt or retrying a request."""
import hashlib
import json
from pathlib import Path
import sys

assert __debug__
root = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(root / "tests"), str(root / "tools")]
from m2_public import run
from m6_fixture import peers

out = Path(sys.argv[1]).resolve()
source = out / "records/m7/aarch64/udp-lanes"
(image,) = source.glob("boot.*")
digest = hashlib.sha256(image.read_bytes()).hexdigest()
assert digest == json.loads((source / "size.json").read_text())["image_sha256"]
vectors = json.loads((source / "vectors.json").read_text())
folder = out / "arm-udp"
folder.mkdir()
failed = []
for i in range(30):
    target = folder / str(i)
    target.mkdir()
    (target / "image.sha256").write_text(digest)
    try:
        run(
            image,
            "industrial-gateway",
            "aarch64",
            target,
            vectors,
            peers=peers,
            wall=True,
        )
    except TimeoutError:
        failed.append(i)
        print("TIMEOUT", i, flush=True)
print("ARM_UDP", 30, "timeouts", failed)
assert not failed
