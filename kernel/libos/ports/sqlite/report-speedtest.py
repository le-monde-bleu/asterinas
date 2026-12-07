#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0

"""Summarize the full-size SQLite Linux ABI and native LibOS pairs."""

import argparse
import json
from pathlib import Path
from statistics import median

from importlib import import_module

FULL_REFERENCE = import_module("compare-speedtest").FULL_REFERENCE


def load(path, backend):
    report = json.loads(path.read_text())
    pairs = report["pairs"]
    if report["scale"] != 1000 or report["cache_pages"] != 65536 or len(pairs) < 2:
        raise ValueError(f"{backend} is missing repeated full-size trials")
    identifiers = None
    for pair in pairs:
        if pair["backend"] != backend:
            raise ValueError(f"unexpected backend in {path}")
        for result in pair["runs"].values():
            case_ids = [case["id"] for case in result["cases"]]
            if len(case_ids) != 32 or (identifiers is not None and identifiers != case_ids):
                raise ValueError("workload case sequence differs")
            identifiers = case_ids
            if tuple(result["verification"]) != FULL_REFERENCE:
                raise ValueError("full-size verification differs")
            if backend == "ext2" and result.get("disk", {}).get("integrity_check") != "ok":
                raise ValueError("missing offline ext2 database integrity evidence")
    return pairs


def seconds(run):
    return run["benchmark_host_ns"] / 1e9


def render(backends):
    print("# SQLite speedtest1 paired comparison\n")
    print("SQLite 3.48.0 ran all 32 cases with verification, size 1000 and 65,536 cache pages. "
          "The paired host monotonic window spans the benchmark start and end markers. "
          "Guest initialization and offline filesystem checks are outside that window.\n")
    print("| Backend | Pair | Order | Native (s) | Linux ABI (s) | Native / Linux ABI |")
    print("| --- | ---: | --- | ---: | ---: | ---: |")
    for backend, pairs in backends.items():
        for pair in pairs:
            a, b = (seconds(pair["runs"][mode]) for mode in ("native", "linux"))
            print(f"| {backend} | {pair['repeat']} | {' then '.join(pair['order'])} | "
                  f"{a:.3f} | {b:.3f} | {a / b:.3f} |")
    for backend, pairs in backends.items():
        ratios = [pair["native_linux_ratio"] for pair in pairs]
        print(f"\n## {backend}\n")
        print(f"The median paired host-time ratio was {median(ratios):.3f}. "
              f"The observed ratios ranged from {min(ratios):.3f} to {max(ratios):.3f}.\n")
        rows = []
        for index, case in enumerate(pairs[0]["runs"]["native"]["cases"]):
            native = [pair["runs"]["native"]["cases"][index]["seconds"] for pair in pairs]
            linux = [pair["runs"]["linux"]["cases"][index]["seconds"] for pair in pairs]
            rows.append((case["id"], case["name"], median(native), median(linux),
                         median(a - b for a, b in zip(native, linux, strict=True))))
        ranked = sorted(rows, key=lambda row: abs(row[4]), reverse=True)
        largest = ", ".join(f"{case:03d} ({delta:+.3f} s)" for case, _, _, _, delta in ranked[:5])
        print(f"The five largest absolute median paired case differences were {largest}.\n")
        print("| Case | Workload | Native median (s) | Linux ABI median (s) | Paired difference (s) |")
        print("| ---: | --- | ---: | ---: | ---: |")
        for case, name, native, linux, delta in rows:
            name = name.replace("|", "\\|")
            print(f"| {case:03d} | {name} | {native:.3f} | {linux:.3f} | {delta:+.3f} |")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ramfs_summary", type=Path)
    parser.add_argument("ext2_summary", type=Path)
    args = parser.parse_args()
    render({
        "RAMFS / tmpfs": load(args.ramfs_summary, "ramfs"),
        "ext2": load(args.ext2_summary, "ext2"),
    })


if __name__ == "__main__":
    main()
