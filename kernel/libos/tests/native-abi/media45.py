# SPDX-License-Identifier: MPL-2.0
"""Read pre-recovery images offline. Never replay journals on originals."""
import json
from pathlib import Path
import subprocess as sp
import sqlite3

for policy in ("synchronous","journal","buffered","defer","until"):
    for cut in ("CLEAN","DIRTY"):
        d=Path("h45")/(cut+policy)
        raw=d/"test.raw"
        state=sp.check_output(["dumpe2fs","-h",str(raw)],text=True)
        state=next(x.split(":",1)[1].strip() for x in state.splitlines() if x.startswith("Filesystem state:"))
        out=d/"main.db"
        sp.run(["debugfs","-R",f"dump /probe.db {out}",str(raw)],check=True)
        listing=sp.check_output(["debugfs","-R","ls -l /",str(raw)],text=True)
        with sqlite3.connect(out.resolve().as_uri()+"?immutable=1",uri=True) as db:
            rows=db.execute("select x from t").fetchall()
        report=dict(state=state,main=rows,journal="probe.db-journal" in listing)
        print(d,report)
        (d/"media.json").write_text(json.dumps(report))
