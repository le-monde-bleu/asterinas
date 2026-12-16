# SPDX-License-Identifier: MPL-2.0
"""Run from the H0-H3-10 evidence directory after collecting QEMU logs."""
import json
from pathlib import Path
groups = {
    "M12f": ["MAIN EXIT worker memory=file=clock=ok"],
    "M12s": ["MAIN EXIT worker memory=file=clock=ok", "SMP leave tid=1", "SMP leave tid=2"],
    "G12f": ["GROUP EXIT requested"],
    "G12SLEEP": ["GROUP EXIT requested"],
    "G12SELECT": ["GROUP EXIT requested"],
    "L12f": ["THREAD LIMIT rounds=3 rejected=3 recovered=3 joined=99"],
    "O12f": ["exhausted=true map_rejected=true recovered=true", "ROLLBACK image=16 stack=16 spaces=released", "ROLLBACK task=16 retries=16 live=0"],
    "C12": ["CLOCK OK"],
    "Q12": ["FIX OK sum=2016 calls=15 pages=12 headers=2"],
}
status = {}
for line in Path("log/status").read_text().splitlines():
    parts = line.split()
    if len(parts) >= 4:
        status[parts[0]] = parts[3]
cases=[]
for name, markers in groups.items():
    for repeat in range(1,4):
        case=f"{name}-{repeat}"
        log=Path(f"log/{case}.log").read_text(errors="replace")
        assert status.get(case) == "rc=33", (case, status.get(case))
        assert all(marker in log for marker in markers), case
        assert "SMP released space=true threads=true" in log, case
        assert "GROUP ESCAPED" not in log and "panicked" not in log, case
        cases.append(case)
Path("boundary-cases.json").write_text(json.dumps(cases,indent=2))
print(f"PASS {len(cases)}/27 boundary and regression boots")
