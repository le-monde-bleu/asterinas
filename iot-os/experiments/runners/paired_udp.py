# SPDX-License-Identifier: MPL-2.0
"""Alternate identical R4 kernel ELFs and R5 media in the same VM."""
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
variants = ["time0", "time1", "workers", "lanes", "slab"]
for i in range(10):
    for j in range(5):
        case = "udp-" + variants[(i + j) % 5]
        images = {
            "r4": out / "path/path-control/x86_64" / case,
            "r5": out / "records/m7/x86_64" / case,
        }
        old = root / "results/r4/records/m7/x86_64" / case
        assert (
            json.loads((old / "size.json").read_text())["elf_sha256"]
            == json.loads((images["r4"] / "size.json").read_text())["elf_sha256"]
        )
        for key in ("vectors.json", "plan.json"):
            assert (
                (old / key).read_text()
                == (images["r4"] / key).read_text()
                == (images["r5"] / key).read_text()
            )
        for stage in ["r4", "r5"] if i % 2 == 0 else ["r5", "r4"]:
            folder = images[stage]
            target = out / "paired" / str(i) / case / stage
            target.mkdir(parents=True)
            image = folder / "boot.iso"
            digest = hashlib.sha256(image.read_bytes()).hexdigest()
            assert (
                digest == json.loads((folder / "size.json").read_text())["image_sha256"]
            )
            (target / "image.sha256").write_text(digest)
            print("START", i, case, stage, flush=True)
            run(
                image,
                "industrial-gateway",
                "x86_64",
                target,
                json.loads((folder / "vectors.json").read_text()),
                peers=peers,
                wall=True,
            )
print("PAIRED_OK")
