# SPDX-License-Identifier: MPL-2.0
"""Legacy entry point."""
from pathlib import Path
import runpy

if __name__ == "__main__":
    runpy.run_path(str(Path(__file__).resolve().parents[2] / "sdk/examples/m7/create.py"), run_name="__main__")
