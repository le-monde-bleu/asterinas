# SPDX-License-Identifier: MPL-2.0
"""Offline checks for a complete H9.5-01 evidence directory."""
import hashlib
import json
from pathlib import Path
import re
import sys

if not __debug__:
    raise SystemExit("assertions required")
root = Path(sys.argv[1])


def read(name):
    return (root / name).read_text(encoding="utf8", errors="replace")


def ordered(log, *items):
    pos = -1
    for item in items:
        assert log.count(item) == 1 and log.index(item) > pos, item
        pos = log.index(item)


def boot(case, *items):
    assert re.search(rf"^{case} .* rc=33 ", read("status"), re.M), case
    log = read(case + ".log")
    assert all(item in log for item in items), case
    assert "panic" not in log.lower() and " FAIL" not in log, case
    assert ("HS EXIT 0" if case.startswith("K") else "SMP released space=true threads=true") in log


manifest = json.loads(read("manifest.json"))
for path, digest in manifest["evidence"].items():
    assert hashlib.sha256((root / path).read_bytes()).hexdigest() == digest, path
assert manifest["evidence"]["audit/edges.csv"] == (
    "f0a6cc7a98ab126b5b7cabda8678ece8d3f286e5c14bce3a150977e64379b186")
images = {p: h for h, p in (row.split() for row in read("images.sha256").splitlines())}
assert images["V90"] == images["V90root/bin/sqlite-txn"] == images["G95V90/guest/memcached"]
for case, elf in (("G95Path", "GP90"), ("G95GP90", "GP90"), ("G95Ng", "H64/nginx.elf"),
                  ("G95SQL", "H64/sqlite-speedtest.elf"), ("H95R", "cutRECOVER"), ("H95C", "cutDIRTY")):
    assert images[case + "/guest/memcached"] == images[elf], case
marker = "V90 PASS exclusive=12 seek=12 unlink=12 reuse=12"
for name in ("K95V90", "G95V90"):
    boot(name, marker)
for name in ("K95KP90", "G95GP90"):
    boot(name, "PATH owner close reopen OK", "PATH full residual=0", "PATH ranges stat rollback OK")
boot("G95Cap90", "CAP ENOSPC=128 EFBIG=2 recovery OK")
boot("G95File90", "H42 unlink identity sync OK")
boot("G95Q", "SUITE OK", "LIMIT OK", "SQLITE_ELF_OK")
boot("G95Roll", "ROLLBACK image=16 stack=16 spaces=released", "ROLLBACK task=16 retries=16 live=0")
boot("K95Life80", "H8 PASS cancel=64")
boot("K95Flags81", "FLAGS PASS alias independent reuse")
boot("K95Write80", "WRITE boundaries OK")
boot("K95N85", "NOTIFY six events OK")
boot("K95S85", "O85 fault ready=0", "O85 event OK")
assert "ok. 5 passed; 0 failed" in read("contracts.out")
for name, mode in (("E", "write50"), ("Full", "full"), ("Path", "path49"), ("locks", "locks"),
                   ("race", "race"), ("alias48", "alias48"), ("Recover", "recover")):
    assert "PASS " + mode in read(name + ".out"), name
    log = read(name + ".serial")
    assert log.count("EXT2 final owner finished") == 1 and "panic" not in log.lower(), name
ordered(read("race.serial"), "PIN old", "REUSED fd=3", "RESUME old", "RACE old=1/65 new=1/66")
ordered(read("alias48.serial"), "ALIAS resumed old handle", "ALIAS old=BAC new=N! OK")
ordered(read("locks.serial"), *(f"LOCK free step={i}" for i in range(1, 8)))
for name in ("data", "inode", "flush"):
    log = read(name + ".serial")
    assert "PASS fault" in read(name + ".out") and "RETRY result=-1 errno=5" in log
    ordered(log, "WRITEBACK error OK", "SQLite ext2 shutdown failed: -5")
    assert "EXT2 final owner finished" not in log
ordered(read("Dirty.serial"), "COMMIT 42", "UNCOMMITTED 99 cacheflush")
assert "PASS crash" in read("Dirty.out") and "not clean" in read("dirty-state")
for name, error in (("Refuse", -5), ("Deny", -22)):
    assert f"PASS rejected {error}" in read(name + ".out")
    assert "TASK begin" not in read(name + ".serial")
ordered(read("Recover.serial"), "reopen rc=0 seen=2", "RECOVER integrity OK", "EXT2 final owner finished")
assert "PASS sqlite-speedtest" in read("SQL.out") and "SQLITE_BENCH_END 0 " in read("SQL.serial")
assert "111130 1e792c9db61996c477b8ab5ce2d690052e8dae74824a430a" in read("SQL.serial")
assert "PASS nginx" in read("Ng.out") and "post-load content verified" in read("Ng.out")
assert re.search(r"Complete requests:\s+1000\b", read("Ng.out"))
assert re.search(r"Failed requests:\s+0\b", read("Ng.out"))

for name, expected in (("K95",0),("K96",5)):
    log = read(name+"W95.log")
    assert "writeback I/O failed" in log
    assert f"WB first=5 alias=0 independent={expected} again=0 late=0" in log
    assert ("HS EXIT 3" if not expected else "HS EXIT 0") in log
for prefix in ("K96", "K96D"):
    boot(prefix+"Owner95", "OWNER split conflict merge close wake exit OK")
    boot(prefix+"Store95", "RDB replacement OK", "AOF append replay OK")
assert images["Store95"] == images["G95Store/guest/memcached"]
ordered(read("Storage.serial"), "RDB replacement OK", "AOF append replay OK",
        "EXT2 final owner finished", "SMP released space=true threads=true")
for order in ("0123","3210","2031"):
    assert "PASS multi trap "+order in read(f"F{order}.out")
    log = read(f"F{order}.serial")
    for phase in ("irq","complete"):
        ordered(log, "MULTI gate tid=2 cleared",
                *(f"ORDER {phase} byte={(8+int(i))*1048576}" for i in order),
                "MULTI survivor")
for case in ("trap","normal"):
    assert "PASS joint "+case in read("FD"+case+".out")
    ordered(read("FD"+case+".serial"),"FD81 retired=true pending=true",
            "FD81 survivor old=A new=B", "JOINT drained discarded=1 segment=released")
for mode in ("none","rdb","aof"):
    value="nil" if mode=="none" else "42"
    boot("K95C95"+mode,"run "+mode+" 2 verified value="+value)
    assert "restart="+("" if value=="nil" else value) in read(mode+".out")
    name=("U" if mode=="none" else "V")+mode
    assert images["H64/redis.elf"] == images["G95"+name+"/guest/memcached"] == images["C95"+mode+"root/bin/redis"]
    for tag in ("serial","restart"):
        assert f"PASS {mode} {tag}" in read(f"{name}-{tag}.out")
        assert "SMP released space=true threads=true" in read(f"{name}.{tag}")
    if mode!="none":
        assert f"CUT {mode} after client acknowledgment" in read("cut"+mode+".out")
        assert f"PASS {mode} restart" in read("cut"+mode+"-restart.out")
assert "DB loaded from incr file" in read("Vaof.restart")
assert "DB saved on disk" in read("Vrdb.serial")
for mode in ("rdb","aof"):
    assert "unsupported syscall 57" in read("background"+mode+".serial")
    assert "background rejected, parent accessible" in read("W"+mode+"-serial.out")
    assert "PASS "+mode+" restart" in read("W"+mode+"-restart.out")
for fault, marker in (("data","I/O error"),("replace","Error moving temp DB file"),
                      ("full","No space left on device")):
    assert "SAVE failure "+fault in read("Save"+fault+".out")
    assert marker in read("Save"+fault+".serial")
    assert "PASS rdb restart" in read("Save"+fault+"-reopen.out")
assert "unsupported syscall 76" in read("torn95.restart")
assert "Size: 58" in read("tail.before") and "Size: 53" in read("tail.after")
assert "PASS aof restart" in read("tail.out")
for name in ("FinalNg","FinalQuit","FinalSQL","FinalRedis"):
    assert "PASS " in read(name+".out"), name
assert "negative path verified" in read("FinalNg.out")
assert "in-flight response verified" in read("FinalQuit.out")
assert "redis shutdown verified" in read("FinalRedis.out")
deltas = {}
for case in ("G97Tap95", "G97DTap95", "K97Tap95", "K97DTap95"):
    boot(case, "HIT BEGIN", "HIT END")
    if case.startswith("G"):
        assert images[case+"/guest/memcached"] == images["Tap95"]
    log=read(case+".log").split("HIT BEGIN",1)[1].split("HIT END",1)[0]
    samples=[dict(re.findall(r"(\w+)=(\d+)", line)) for line in log.splitlines() if "HITS95 " in line]
    assert len(samples)==2,case
    start,end=samples
    row={key:int(end[key])-int(value) for key,value in start.items()}
    deltas[case]=row
    for key in (["existing","relation"] + (["valid","allocate","sync"] if "DTap" in case else ["insert","read_window"])):
        assert row[key]>0,(case,key)
assert deltas["K97DTap95"]["acquire"]>0 and deltas["G97Tap95"]["acquire"]>0
assert "HIT map rejected errno=95" in read("G97DTap95.log")
tap_inputs={h for h, _ in (row.split() for row in read("tapinput.sha").splitlines())}
assert tap_inputs == {images["Tap95"]}
sources={f:h for h,f in (row.split() for row in read("src.sha").splitlines())}
for name in ("lib.rs","descriptor.rs","descriptor/vfs_file.rs"):
    path="kernel/libos/ports/memcached/guest/src/"+name
    assert hashlib.sha256((root/"matrix"/Path(name).name).read_bytes()).hexdigest()==sources[path]
matrix=read("matrix6.out")
modes=set(re.findall(r"^PASS (\S+) ",matrix,re.M))
assert len(modes)==30 and len(re.findall("^REJECT ",matrix,re.M))==16
for name in modes:
    tree=read("matrix/"+name+".tree")
    assert "aster-core " not in tree
    assert ("aster-vfs " in tree)==("aster-open-file " in tree or name=="thumbnailer-http")
    if name.startswith("nginx") or name=="redis":
        assert "aster-ext2 " not in tree
        features=read("matrix/"+name+".features").splitlines()[0].split(") ")[-1]
        assert "file-map" not in features and "record-lock" not in features
print("H9.5 evidence checks OK. See review.md for scope and outstanding gates.")
