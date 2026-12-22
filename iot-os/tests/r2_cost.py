# SPDX-License-Identifier: MPL-2.0
"""Measure a resident host resolver separately from guest consumption and compilation."""
import gc
import json
from pathlib import Path
from statistics import median
import sys
import tempfile
from time import perf_counter_ns
import tracemalloc

root = Path(sys.argv[1]).resolve()
sys.path.insert(0, str(root / "tools"))
import extensions as sdk

assert __debug__
review = root / "critical/approval.json"
for name in ("product", "fifo", "bitmap", "edf"):
    path = root / f"applications/window/{name}.toml"
    snap = sdk.inspect(path, review)
    samples = []
    for _ in range(21):
        start = perf_counter_ns()
        sdk.inspect(path, review)
        samples.append(perf_counter_ns() - start)
    gc.collect()
    tracemalloc.start()
    with tempfile.TemporaryDirectory() as td:
        plan = sdk.inspect(path, review)
        peak = tracemalloc.get_traced_memory()[1]
        tracemalloc.stop()
        profile = sdk.assemble(Path(td), plan)
        size = (profile / "plan.json").stat().st_size
    print(
        json.dumps(
            dict(
                config=name,
                samples_ns=samples,
                median_ns=median(samples),
                peak_python_bytes=peak,
                plan_bytes=size,
            )
        )
    )
