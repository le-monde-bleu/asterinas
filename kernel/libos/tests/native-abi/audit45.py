# SPDX-License-Identifier: MPL-2.0
"""Verify H4 round two from the archive root, including negative outcomes."""
from pathlib import Path
import hashlib
import json
import re

if not __debug__:
    raise SystemExit("assertions required")

def text(p):
    return Path(p).read_text(encoding="utf8",errors="replace")

def case(name, outcome):
    base="h45/"+name
    serial=text(base+"/serial")
    report=text(base+".out")
    assert "panic" not in serial.lower() and "DMA remapping enabled" in serial,name
    if outcome:
        assert "PASS "+outcome in report,name
        if outcome not in ("fault","crash"):
            assert "exit 33" in report and "SMP released space=true threads=true" in serial,name
    else:
        assert "exit 65" in report,name
    return serial

def speed(s):
    assert "SQLITE_BENCH_BEGIN 5 65536 " in s and "SQLITE_BENCH_END 0 " in s and "H44 integrity ok" in s
    return re.search(r"Verification Hash: (\d+ [0-9a-f]+)",s).group(1)

ref=speed(text("h45/linux"))
for label in ("KS45","GS45"):
    s=text("log/"+label+".log")
    assert speed(s)==ref and ("HS EXIT 0" if label=="KS45" else "SMP released space=true threads=true") in s
    assert re.search("^"+label+r" .* rc=33",text("log/status"),re.M)

for m in ("synchronous","journal","buffered","defer","until"):
    for cut in ("CLEAN","DIRTY"):
        tag=cut+m
        s=case(tag,"crash")
        assert s.index("COMMIT 42")<s.index("CUT HERE") and "EXT2 final owner" not in s
        assert ("UNCOMMITTED 99" in s)==(cut=="DIRTY")
        sha=hashlib.sha256(Path("h45/"+tag+"/test.raw").read_bytes()).hexdigest()
        assert "cut "+sha in text("h45/"+tag+".out")
        assert "initial "+sha in text("h45/"+tag+"-back.out")
        media=json.loads(text("h45/"+tag+"/media.json"))
        assert media["journal"]==(cut=="DIRTY")
        assert media["state"]==("not clean" if m=="until" else "clean")
        assert media["main"]==[[99 if cut=="DIRTY" and m!="buffered" else 42]]
        if m=="until":
            assert "guest storage rejected: -5" in case(tag+"-back",None)
            recovered=case(tag+"-repaired","recover")
        else:
            recovered=case(tag+"-back","recover")
        assert "RECOVER integrity OK" in recovered
    if m in ("defer","until"):
        continue
    assert speed(case("Speed"+m,"speed"))==ref
    s=case("After45"+m,"race")
    assert s.index("PIN old")<s.index("REUSED fd=")<s.index("RESUME old")<s.index("RACE old=1/65 new=1/66")
    for kind in ("FULL","DATA"):
        s=case("Err"+kind+m,"fault")
        assert "IoError" in s and "RETRY result=-1 errno=5" in s and "SQLite ext2 shutdown failed: -5" in s
        assert "EXT2 final owner finished" not in s
        if m=="synchronous":
            assert "PWRITE result=-1 errno=5" in s and "CLOSE result=0" in s
        else:
            assert "PWRITE result=1 errno=0" in s and "SYNC result=-1 errno=5" in s and "CLOSE result=-1 errno=5" in s
assert "RACE old=0/0 new=1/66" in case("Before45",None)
print("Race baseline reproduced, fixed 3/3. EIO 6/6. Direct recovery 8/10, offline recovery 2/2.")
print("Scale 5 Linux reference and five VM results agree",ref)
