# SPDX-License-Identifier: MPL-2.0
"""Compare R5 and R6 using the same matrix as the R5 report."""
from pathlib import Path
import runpy
import sys

if __name__ == "__main__":
    sys.argv.append("--r6")
    runpy.run_path(str(Path(__file__).with_name("r5.py")), run_name="__main__")
