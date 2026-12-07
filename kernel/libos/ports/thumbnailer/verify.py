#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess


def extract(log):
    match, = re.finditer(rb"^SEBS-JPEG ([0-9]+)\r?\n([0-9a-f]+)\r?$", log, re.MULTILINE)
    image = bytes.fromhex(match[2].decode("ascii"))
    if len(image) != int(match[1]):
        raise ValueError("incomplete JPEG frame")
    return image


def decode(djpeg, path):
    ppm = subprocess.check_output([djpeg, "-strict", "-pnm", str(path)])
    match = re.match(rb"P6\s+(\d+)\s+(\d+)\s+255\s", ppm)
    if match is None:
        raise ValueError(f"unexpected djpeg output for {path}")
    width, height = map(int, match.groups())
    pixels = ppm[match.end():]
    if len(pixels) != width * height * 3:
        raise ValueError(f"invalid pixel count for {path}")
    return (width, height), pixels


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("djpeg")
    parser.add_argument("input", type=Path)
    parser.add_argument("reference", type=Path)
    parser.add_argument("linux_serial", type=Path)
    parser.add_argument("native_serial", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir()

    (source_width, source_height), _ = decode(args.djpeg, args.input)
    scale = min(200 / source_width, 200 / source_height)
    expected = int(source_width * scale), int(source_height * scale)
    images = {"reference": args.reference.read_bytes()}
    for name, log in (("linux", args.linux_serial), ("native", args.native_serial)):
        images[name] = extract(log.read_bytes())
    reports = {}
    for name, image in images.items():
        path = args.output / f"{name}.jpg"
        path.write_bytes(image)
        dimensions, pixels = decode(args.djpeg, path)
        if dimensions != expected:
            raise ValueError(f"{name} dimensions {dimensions} != {expected}")
        reports[name] = {
            "dimensions": dimensions,
            "jpeg_bytes": len(image),
            "jpeg_sha256": hashlib.sha256(image).hexdigest(),
            "pixels_sha256": hashlib.sha256(pixels).hexdigest(),
        }
    if any(report["pixels_sha256"] != reports["reference"]["pixels_sha256"]
           for report in reports.values()):
        raise ValueError("guest pixels differ from the reference")
    print(json.dumps(reports, indent=2))


if __name__ == "__main__":
    main()
