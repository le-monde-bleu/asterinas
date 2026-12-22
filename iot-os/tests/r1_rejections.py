# SPDX-License-Identifier: MPL-2.0
"""Match historical host diagnostics including multiplicity, not just success markers."""
import ast
from collections import Counter
import csv
import json
from pathlib import Path
import re
import sys

assert __debug__
root = Path(sys.argv[1]) if len(sys.argv)>1 else Path(__file__).resolve().parents[1] / "results"
out = root / (sys.argv[2] if len(sys.argv)>2 else "r1")
host = (out/"host.log").read_text()
compat = (out/"compat.log").read_text()
assert "PASS M1 HOST" in compat and "PASS M2 HOST" in compat and "LAYERS_OK" in compat
assert "PASS R1 differential" in host


def lines(log):
    # Python sets can render with a different order on each invocation.
    def canonical(match):
        return repr(sorted(ast.literal_eval(match[0])))
    return Counter(re.sub(r"\{'[a-z_]+'(?:, '[a-z_]+')+\}", canonical, row)
                   for row in log.splitlines() if row.startswith(("BLOCK ", "REJECT ")))


with (out/"rejections.csv").open("w", newline="") as file:
    writer = csv.writer(file, lineterminator="\n")
    writer.writerow(["archive", "reason", "count"])
    counts = Counter()
    for source, ref in [("compat", compat), ("modules", host)]:
        available = lines(ref)
        for path in sorted((root/"m7").glob("*host*.txt")):
            if (path.name == "host.txt") != (source == "compat"):
                continue
            expected = lines(path.read_text())
            assert not expected - available, (path, expected-available)
            available.subtract(expected)
            for diagnostic, count in sorted(expected.items()):
                writer.writerow([path.name, diagnostic, count])
                counts[source] += count
print("PASS archived diagnostics", dict(counts))
checks = {}
for line in host.splitlines():
    if line.startswith("DIFF "):
        _, suite, data = line.split(" ", 2)
        assert suite not in checks
        checks[suite] = Counter(row[0] for row in json.loads(data))
assert set(checks) == {"m3", "m4", "m5", "m6", "m7"}
print("PASS differential", dict(sum(checks.values(), Counter())))
