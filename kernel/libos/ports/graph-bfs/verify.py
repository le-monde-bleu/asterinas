#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0

import argparse
import hashlib
import json
from pathlib import Path
import re
import runpy


def frames(data):
    for marker in re.finditer(rb"^SEBS-BFS ([0-9]+)\r?\n", data, re.MULTILINE):
        length = int(marker[1])
        body = data[marker.end():marker.end() + length]
        if len(body) != length or data[marker.end() + length:][:1] not in (b"\n", b"\r"):
            raise ValueError("incomplete BFS result")
        yield body


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("sebs_input", type=Path)
    parser.add_argument("serial", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("sizes", nargs="+", type=int)
    args = parser.parse_args()
    validate = runpy.run_path(str(args.sebs_input))["validate_output"]
    args.out.mkdir()
    report = {}
    for size, body in zip(args.sizes, frames(args.serial.read_bytes()), strict=True):
        result = json.loads(body)
        error = validate(None, {"size": size, "seed": 42}, result, "cpp")
        if error:
            raise ValueError(error)
        (args.out / f"{size}.json").write_bytes(body + b"\n")
        report[size] = {
            "bytes": len(body),
            "sha256": hashlib.sha256(body).hexdigest(),
            "measurement_us": result["measurement"],
        }
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
