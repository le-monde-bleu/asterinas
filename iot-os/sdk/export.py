# SPDX-License-Identifier: MPL-2.0
"""Export the independent M7 client and optional verification tools."""
import argparse
import json
from pathlib import Path
import shutil

root = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser()
parser.add_argument("destination", type=Path)
parser.add_argument("--client-only", action="store_true")
args = parser.parse_args()
files = {p.name: p for p in (root / "sdk/examples/m7").iterdir() if p.is_file()}
if not args.client_only:
    paths = json.loads((root / "tests/compat/r5-paths.json").read_text())
    for old, new in paths.items():
        if old.startswith("developer/m7/") and not new.startswith("sdk/"):
            source = root / new
            if source.name in files or not source.is_file():
                raise ValueError(new)
            files[source.name] = source
args.destination.mkdir()
for name, source in sorted(files.items()):
    shutil.copyfile(source, args.destination / name)
print("Exported", len(files), "files to", args.destination)
