# SPDX-License-Identifier: MPL-2.0
"""Check the H9.5-02 evidence bundle. Historical failures stay visible."""
import hashlib
import json
from pathlib import Path
import sys

root = Path(sys.argv[1])
if not __debug__:
    raise SystemExit("run without -O")
manifest = json.loads((root / "manifest.json").read_bytes())
files = {p.relative_to(root).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
         for p in root.rglob("*") if p.is_file() and p != root / "manifest.json"}
assert files == manifest["files"], "bundle differs from manifest"


def read(name):
    return (root / name).read_text(errors="replace")


def expect(name, *markers):
    log = read(name)
    pos = 0
    for marker in markers:
        i = log.find(marker, pos)
        assert i >= 0, (name, marker)
        pos = i + len(marker)


life = "CANCEL EINTR owner held pipe closed rounds=8"
bus = "FAULT revoked=16 bus=16 segv=0 regrow=zero"
expect("linux.out", life, bus)
for disk in ("", "D"):
    expect(f"K96{disk}Life952.log", life, "bus=0 segv=16 regrow=zero", "HS EXIT 0")
    expect(f"K952{disk}Life952.log", life, bus, "HS EXIT 0")
expect("K952S85.log", "EACCES", "O85 event OK", "HS EXIT 0")
released = "SMP released space=true threads=true"
expect("G952T.log", "aliases=2 revoked", "UserException", "replacement=42 OK",
       released, "SMP worker failure observed")
for size in ("16384", "65536"):
    name = "B952"+size
    expect(name+".cfg", "libos.sqlite_ext2_writes=buffered", "libos.ext2_batch_bytes="+size)
    expect(name+".log", "BATCH 65536 visible alias-sync directory-sync OK",
           "EXT2 final owner finished", released)
    assert (root/(name+".bin")).read_bytes() == b"".join(bytes([x])*4096 for x in range(65,81))
expect("B952123.log", "guest storage rejected: -22")
expect("G952X.log", "CROSS busy identity replace move deny sync OK", released)
assert read("x.result") == "42"
for case in ("Def","Cut","Bg","E1","E2"):
    expect(case+"--restart.out", "GET h95", "42", "PASS aof restart")
    expect(case+".restart", "Ready to accept connections", "EXT2 final owner finished", released)
    if case.startswith("E"):
        expect(case+".out", "GET h95", "42", "AOF no positive acknowledgment")
        expect(case+".serial", "Error writing to the AOF file: I/O error", released)
    else:
        expect(case+".ls", ".base.rdb", ".incr.aof", ".manifest")
expect("Def.out", "PASS aof serial")
expect("Cut--cut.out", "CUT aof after client acknowledgment")
expect("Bg--background.out", "background rejected, parent accessible")
wb = "WB first=5 alias=0 independent=5 again=0 late=0"
expect("lineio.log", "sector 1608", wb, "HS EXIT 0")
expect("K952W95.log", "writeback I/O failed", wb, "HS EXIT 0")
for name in ("linok.log","K952PPre952.log"):
    expect(name, "WB first=0 alias=0 independent=0 again=0 late=0", "HS EXIT 3")
for order in ("01","10"):
    label = "Order952"+order
    expect(label+".out", "write 0 b'A'", "write 1 b'B'",
           *(f"reply {i} redirty True" for i in order), "write 0 b'Z'", "final [bytearray(b'Z'), bytearray(b'B')]")
    expect(label+".log", "ORDER redirty", *(f"ORDER synced {i}" for i in order),
           "ORDER final sync OK", "HS EXIT 0")
expect("K952RReject952.log", "H952 reject data before submit", "H952 retry data",
       "WB first=16 alias=0 independent=0 again=0 late=0", "HS EXIT 0")
assert (root/"refuse.bin").read_bytes() == b"X"*4096
for name in ("K952Owner952.log", "linowner.log"):
    ids = read(name).split("OWNER identity ")[1].splitlines()[0].split()
    dev, ino = ids[0].split("/")
    dev2, ino2 = ids[1].split("/")
    assert dev != dev2 and ino == ino2
    expect(name, "OWNER identity", "OWNER dup2 two mounts child exit rounds=8 OK", "HS EXIT 0")
matrix = read("matrix.out").splitlines()
assert len(set(matrix)) == len(matrix) == 49
assert sum(line.startswith("PASS ") for line in matrix) == 31
assert sum(line.startswith("REJECT ") for line in matrix) == 18
for line in matrix:
    name = line.split()[1]
    if line.startswith("PASS "):
        expect("matrix/"+name+".check", "Finished")
        assert read("matrix/"+name+".features") and read("matrix/"+name+".tree")
    else:
        expect("matrix/reject-"+name+".log", "error:")
states = {s.split()[0]: s.split()[3] for s in read("status").splitlines()}
assert len(states) == len(read("status").splitlines()) == 16
for label, rc in states.items():
    assert rc == ("rc=65" if label in {"G952T", "B952123"} else "rc=33")
for name in ("Def","Cut","Bg","E1","E2","B952123","B95216384","B95265536",
             "x","life","life2","pre","refuse","Order95201","Order95210"):
    f = root/(name+".fsck")
    expect(f.name, "Pass 5", "files (")
    assert "WARNING" not in read(f.name)
print("H9.5-02 evidence verified", len(files), "files. See review.md for open gates.")
