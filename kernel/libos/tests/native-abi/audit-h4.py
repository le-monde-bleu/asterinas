# SPDX-License-Identifier: MPL-2.0
"""Check the H4 pilot evidence from the archive root, with assertions enabled."""
from pathlib import Path
import re

if not __debug__:
    raise SystemExit("enable assertions")
def read(path):
    return Path(path).read_text(encoding="utf-8",errors="replace")

def digest(log):
    assert "SQLITE_BENCH_END 0 " in log and "H44 integrity ok" in log
    return re.search(r"Verification Hash: (\d+ [0-9a-f]+)",log).group(1)

expected = digest(read("h4/linux44"))
status = read("log/status").splitlines()
for group in ["K4h4test","G4file","cap4","K4speed44","G4speed44"]:
    for n in range(1,4):
        tag = f"{group}-{n}"
        log = read(f"log/{tag}.log")
        assert [line.split()[3] for line in status if line.startswith(tag+" ")] == ["rc=33"],tag
        assert "panic" not in log.lower(),tag
        if group.startswith("K"):
            assert "HS EXIT 0" in log,tag
        else:
            assert "SMP released space=true threads=true" in log,tag
        if "speed" in group:
            assert digest(log)==expected,tag
        elif group=="cap4":
            assert "CAP ENOSPC=128 EFBIG=2 recovery OK" in log,tag
        else:
            assert "H41 path stat lock OK" in log and "H42 unlink identity sync OK" in log,tag
    print("PASS",group,3)
for mode,directory,report,marker in [
    ("lifetime","lifetime43","life","MAIN EXIT worker memory=file=clock=ok"),
    ("disk","disk43","disk","SQLITE_ELF_OK"),
    ("reopen","reopen43","reopen","REOPEN_SQLITE_OK rows=2000 commits=21 integrity=ok"),
    ("full","full44disk","full","EXT2 ENOSPC recovered"),
    ("speed","speed44disk","speedlog","H44 integrity ok"),
]:
    log=read(directory+"/serial")
    assert "PASS "+mode in read("h4/"+report),mode
    assert log.index(marker)<log.index("EXT2 final owner finished")<log.index("SMP released space=true threads=true")
    if mode=="speed":
        assert digest(log)==expected
    print("PASS",mode)
print("H4 pilot 20/20",expected)
