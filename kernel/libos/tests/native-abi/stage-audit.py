# SPDX-License-Identifier: MPL-2.0
"""Check the bounded H0-H3 regression evidence without treating boot as success."""
import json
from pathlib import Path
import re
import subprocess as sp
import sys

root = Path(".")
status = (root/"log/status").read_text()
results = []
groups = {
    "K9bp9N": "SUITE OK", "G9bN": "SUITE OK",
    "K9bp9H": "CLOCK OK", "G9bH": "CLOCK OK",
    "K9bp9J": "FIX OK sum=2016", "G9bJ": "FIX OK sum=2016",
    "K9ap9N": "SUITE OK", "G9aN": "SUITE OK",
    "K9ap9H": "CLOCK OK", "G9aH": "CLOCK OK",
    "K9ap9J": "FIX OK sum=2016", "G9aJ": "FIX OK sum=2016",
    "K9ap9I": "FD IDENTITY OK", "G9aI": "FD IDENTITY OK",
}
for group, marker in groups.items():
    for i in (1, 2, 3):
        name = f"{group}-{i}"
        rows = [s for s in status.splitlines() if s.startswith(name+" ")]
        assert len(rows) == 1 and " rc=33 " in rows[0]+" ", rows
        log = (root/f"log/{name}.log").read_text(errors="replace")
        assert marker in log and "panic" not in log.lower(), name
        if group.startswith("K"):
            assert "HS EXIT 0" in log, name
        if "9a" in group and group.endswith("N"):
            assert "AUDIT clock sample=10000" in log, name
        if "9a" in group and group.endswith("I"):
            assert "AUDIT gate offset=10001 phase=2" in log, name
            event = "notify" if group.startswith("K") else "trigger"
            assert log.count(f"AUDIT {event} offset=8001") == 1, name
            for offset in (20001, 8002):
                assert f"AUDIT {event} offset={offset}" not in log, name
        if "9a" in group and group.endswith("J"):
            section = log.split("FIX BYTES=")[1].split("FIX OK")[0]
            calls = re.findall(r"FIX SQL17 fd=(\d+) off=(\d+) len=(\d+) ret=(-?\d+)", section)
            shared = re.findall(r"AUDIT read fd=(\d+) offset=(\d+) len=(\d+)", section)
            assert len(calls) == len(shared) == 15, (name, len(calls), len(shared))
            assert [c[:3] for c in calls] == shared, name
            assert sum(int(c[3]) == 4096 for c in calls) == 12, name
            assert "FIX VFS reads=14" in log, name
        results.append({"case": name, "exit": 33, "marker": marker, "pass": True})
for group, kind in [("xM9f", "parent"), ("xR9d", "rollback")]:
    for i in (1, 2, 3):
        name = f"{group}{i}"
        rows = [s for s in status.splitlines() if s.startswith(name+" ")]
        assert len(rows) == 1, rows
        code = int(re.search(r"rc=([0-9]+)", rows[0])[1])
        sp.run([sys.executable, str(Path(__file__).with_name("verify-stage.py")),
                kind, str(code), f"log/{name}.log"], check=True)
for case in ["disk9", "reopen9", "stop9"]:
    for i in (1, 2, 3):
        path = root/f"log/{case}-{i}"
        expected = {"disk9": "PASS disk", "reopen9": "PASS reopen", "stop9": "PASS graceful"}[case]
        assert expected in path.read_text(errors="replace"), path
assert "PASS network" in (root/"log/net9").read_text()
assert "guest storage rejected: -2" in (root/"log/no9.log").read_text(errors="replace")
assert re.search(r"^no9 .* rc=65 ", status, re.M), "missing-disk exit"
modes = ["graph-bfs", "iperf3", "graph-bfs-http", "thumbnailer", "thumbnailer-http"]
for mode in modes:
    assert "BUILT "+mode in (root/"log/matrix9").read_text(), mode
for cfg in ["G9bN", "G9bH", "E9", "Z9"] + ["C9"+m for m in modes]:
    deps = (root/f"evidence/{cfg}.deps").read_text()
    assert not re.search(r"^aster-core ", deps, re.M), cfg
    assert re.search(r"^aster-linux-ops ", deps, re.M), cfg
capabilities = {
    "G9bH": (set(), {"aster-block", "aster-ext2", "aster-ramfs", "aster-bigtcp", "aster-network"}),
    "G9bN": ({"aster-ramfs"}, {"aster-block", "aster-ext2", "aster-bigtcp", "aster-network"}),
    "E9": ({"aster-block", "aster-ext2"}, {"aster-ramfs", "aster-bigtcp", "aster-network"}),
    "Z9": ({"aster-bigtcp"}, {"aster-block", "aster-ext2", "aster-ramfs"}),
}
for cfg, (needed, excluded) in capabilities.items():
    names = {line.split()[0] for line in (root/f"evidence/{cfg}.deps").read_text().splitlines() if line.split()}
    assert needed <= names and not names.intersection(excluded), (cfg, names.intersection(excluded))
assert "3 passed; 0 failed" in (root/"log/unit9").read_text()
(root/"R9report").mkdir(exist_ok=True)
(root/"R9report/cases.json").write_text(json.dumps(results, indent=2)+"\n")
print("PASS stage", len(results), "K/G boots; device/network/matrix/unit checks passed")
