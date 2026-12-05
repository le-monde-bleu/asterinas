# SPDX-License-Identifier: MPL-2.0

"""Compare manual and background polling at fixed RAMFS HTTP semantics."""

import argparse
import json
from pathlib import Path
from statistics import median
import subprocess
import sys


TAP_RUN = """
ip link set lo up
ip tuntap add dev libos-test mode tap
ip addr add 10.0.2.2/24 dev libos-test
ip link set libos-test up
exec "$@"
"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="new directory for the raw and paired reports")
    parser.add_argument("--pairs", type=int, default=3)
    parser.add_argument("--requests", type=int, default=300)
    parser.add_argument("--source-commit", help="revision of an exported source tree")
    args = parser.parse_args()
    if args.pairs < 2 or not 1 <= args.requests <= 12_768:
        parser.error("require two or more pairs and 1–12768 requests per run")

    acceptance = Path(__file__).resolve().with_name("http_release_test.py")
    revision = args.source_commit
    if revision is None:
        revision = subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=acceptance.parent, text=True,
        ).strip()
    args.directory.mkdir()
    pairs = []
    for number in range(1, args.pairs + 1):
        order = ("manual", "background") if number % 2 else ("background", "manual")
        runs = {}
        for strategy in order:
            report_path = args.directory / f"{number}-{strategy}.json"
            subprocess.run([
                "unshare", "--net", "--", "sh", "-eu", "-c", TAP_RUN, "tap",
                sys.executable, str(acceptance), "--network", "tap",
                "--file-backend", "ramfs", "--file-size", "32768",
                "--requests", str(args.requests), "--concurrency", "1",
                "--polling", strategy, "--report", str(report_path),
            ], check=True)
            report = json.loads(report_path.read_text(encoding="utf-8"))
            runs[strategy] = report["workload"]
        manual, background = runs["manual"], runs["background"]
        pairs.append({
            "order": order,
            "runs": runs,
            "background_throughput_change_percent": (
                100 * (background["verified_responses_per_s"]
                       / manual["verified_responses_per_s"] - 1)
            ),
            "background_p95_change_percent": (
                100 * (background["p95_ms"] / manual["p95_ms"] - 1)
            ),
        })

    summary = {
        "source_revision": revision,
        "pairs": pairs,
        "median_background_throughput_change_percent": median(
            pair["background_throughput_change_percent"] for pair in pairs
        ),
        "median_background_p95_change_percent": median(
            pair["background_p95_change_percent"] for pair in pairs
        ),
    }
    (args.directory / "summary.json").write_text(
        json.dumps(summary, indent=2) + "\n", encoding="utf-8",
    )


if __name__ == "__main__":
    main()
