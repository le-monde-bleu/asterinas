# SPDX-License-Identifier: MPL-2.0
"""Test-only counterfactual for host memory. No boot or deployment."""
from pathlib import Path
import json
import runpy
import subprocess
import sys

assert __debug__
root = Path(sys.argv[1]).resolve()
cost = Path(__file__).resolve().parents[2] / "tests/r2_cost.py"
if len(sys.argv) == 2:
    for mode in ("hold", "release", "release", "hold"):
        output = subprocess.check_output(
            [sys.executable, "-B", __file__, root, mode], text=True
        )
        print(mode, {row["config"]: row["peak_python_bytes"]
                     for row in map(json.loads, output.splitlines())})
else:
    sys.path.insert(0, str(root / "tools"))
    from assembler.modules import Selection

    original = Selection.runtime

    def shortened(self):
        result = original(self)
        self.approved = None
        return result

    if sys.argv.pop() == "release":
        Selection.runtime = shortened
    runpy.run_path(str(cost), run_name="__main__")
