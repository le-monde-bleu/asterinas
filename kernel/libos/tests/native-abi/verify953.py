# SPDX-License-Identifier: MPL-2.0
"""Verify the H9.5-03 local test artifacts, including failed controls."""
import hashlib
import json
from pathlib import Path
import re
import struct
import sys

root = Path(sys.argv[1])
if not __debug__:
    raise SystemExit("run without -O")
manifest = json.loads((root / "manifest.json").read_bytes())
files = {p.relative_to(root).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
         for p in root.rglob("*") if p.is_file() and p != root / "manifest.json"}
assert files == manifest["files"], "bundle differs from manifest"


def raw(name):
    return (root / name).read_bytes()


def read(name):
    return raw(name).decode(errors="replace")


def expect(name, *markers):
    body = read(name)
    pos = 0
    for marker in markers:
        i = body.find(marker, pos)
        assert i >= 0, (name, marker)
        pos = i + len(marker)


def fsck(label):
    name = label+".fsck"
    expect(name, "Pass 5", "files (")
    assert "WARNING" not in read(name)


def sync(prefix, phase):
    name = prefix+"953"+phase
    rejected = prefix == "Ref"
    first = 16 if rejected else (0 if phase=="clean" else 5)
    other = 5 if phase=="data" and not rejected else 0
    mode = "reject" if rejected else phase
    expect(name+".log", f"SYNC {mode} first={first} alias=0 independent={other} again=0 late=0 dir=0",
           "SYNC closed OK", "HS EXIT 0")
    trace = read(name+".out").splitlines()
    assert "targets 201 4" in trace
    failures = [line.split()[1] for line in trace if line.endswith("errno 5")]
    assert failures == ([phase] if first==5 else []), name
    if rejected:
        expect(name+".log","H953 refused "+phase,"H953 submit "+phase)
        assert read(name+".log").count("H953 refused ") == 1
    if name == "New953inode":
        expect(name+".out", "NBD inode 16384 4096 errno 5", "NBD inode 16384 4096 errno 0",
               "NBD flush 0 0 errno 0")
    # imap /check reports inode 12 at offset 0x580. i_size_lo at +4.
    size = struct.unpack_from("<I", raw(name+".inode"),0x584)[0]
    assert size == (4096 if name in {"Old953inode","Diff953inode","Diff953data"} else 4095), name
    content = raw(name+".bin")
    assert len(content) == (4096 if name in {"Old953inode","Diff953inode"} else 4095), name
    if first==5 and phase=="data":
        assert content == raw("original.bin")[:4095]
    else:
        assert content[:4095] == b"Y"*4095
    fsck(name)


expect("imap", "block 4, offset 0x0580")
sync("Old","inode")
for p in ("clean","data","inode","flush"):
    sync("New",p)
    sync("Diff",p)
    if p!="clean":
        sync("Ref",p)
for seq in ("01","10"):
    name="Order953"+seq
    expect(name+".out","write 0 b'A'","write 1 b'B'",*(f"reply {i} redirty True" for i in seq),
           "write 0 b'Z'", "final [bytearray(b'Z'), bytearray(b'B')]")
    # The two burst replies can be coalesced. Each thread must return
    # exactly once, but its scheduling order is not the NBD order.
    log=read(name+".log")
    assert sorted(re.findall(r"ORDER synced (\d)",log))==["0","1"]
    expect(name+".log","ORDER redirty","ORDER synced","ORDER final sync OK","HS EXIT 0")
    fsck(name)
for app in ("base","fixed"):
    for seq in ("01","10"):
        name=app+"953"+seq
        first,second=seq
        middle=("bounded release after 2s 0" if app=="base" and seq=="01"
                else "observed sync "+first)
        expect(name+".out","reply "+first+" redirty True",middle,
               "reply "+second+" redirty True","write 0 b'Z'","final [bytearray(b'Z'), bytearray(b'B')]")
        expect(name+".log","ORDER redirty","ORDER synced "+first,"ORDER synced "+second,
               "ORDER final sync OK","HS EXIT 0")
        fsck(name)
for case in ("V90","KP90","S85","Owner952","Life952","DLife952"):
    expect("K953"+case+".log","HS EXIT 0")
for disk in ("","D"):
    expect("K953"+disk+"Life952.log","CANCEL EINTR owner held pipe closed rounds=8",
           "FAULT revoked=16 bus=16 segv=0 regrow=zero")
expect("K953Owner952.log","OWNER dup2 two mounts child exit rounds=8 OK")
expect("K953S85.log","O85 event OK")
for label in ("K953V90","G953V90"):
    expect(label+".log","V90 PASS exclusive=12 seek=12 unlink=12 reuse=12")
for label in ("K953KP90","G953GP90"):
    expect(label+".log","PATH full residual=0","PATH faults recovery OK")
released="SMP released space=true threads=true"
expect("G953L.log","LEASE rounds=16 failed=1/1/0/0 retried=1/0/0/1 final=0/0/0/0 OK",released)
negative = "NEG rounds=16 locks=EOPNOTSUPP maps=ENODEV anonymous ordinary dup OK"
expect("G953N.log",negative,released)
expect("Trace953G953N.log",negative,released)
expect("Trace953B95265536.log","Found device: Block","BATCH 65536 visible",released)
assert "Found device: Block" not in read("Trace953G953N.log")
def trace(label):
    return re.sub(r"0x[0-9a-f]+","PTR",read("Trace953"+label+".trace")).splitlines()
silent = trace("G953N")
active = trace("B95265536")
assert silent == trace("Halt953") == active[:len(silent)]
assert not any("handle_write" in line for line in silent)
assert any("handle_write" in line for line in active)
expect("G953Cap90.log","CAP ENOSPC=128 EFBIG=2 recovery OK",released)
expect("FSQL.out","PASS sqlite-speedtest")
expect("FSQL.serial","Verification Hash: 111130 1e792c9db61996c477b8ab5ce2d690052e8dae74824a430a","SQLITE_BENCH_END 0",released)
expect("FNg.out","Complete requests:      1000","Failed requests:        0","post-load content verified","PASS nginx")
expect("FQuit.out","new connection denied during drain","in-flight response verified","nginx shutdown verified","PASS nginx")
expect("Redis.out","post-load content verified","redis shutdown verified","PASS redis")
for name in ("Aof","Rdb"):
    expect(name+".out","PASS "+name.lower()+" serial")
    expect(name+"--restart.out","GET h95","42","PASS "+name.lower()+" restart")
    expect(name+".restart","EXT2 final owner finished",released)
    fsck(name)
matrix=[line for line in read("matrix.out").splitlines()
        if line.strip()!="Blocking waiting for file lock on package cache"]
assert len(set(matrix))==len(matrix)==52
assert sum(line.startswith("PASS ") for line in matrix)==31
assert sum(line.startswith("REJECT ") for line in matrix)==21
for line in matrix:
    key=line.split()[1]
    if line.startswith("PASS "):
        expect("matrix/"+key+".check","Finished")
        assert read("matrix/"+key+".features") and read("matrix/"+key+".tree")
    else:
        expect("matrix/reject-"+key+".log","error:")
expect("matrix.out","REJECT ram-file,disk-file","REJECT object-file,sqlite-ext2","REJECT file-service,file-map")
# Final cache split: verify runtime behavior, feature closure and link samples.
root = root/"final"
for label in ("M954object-private","M954object-map","M954L","M954N","M954GP90","M954V90","M954Cap90","Trace954M954N"):
    expect("status", label+" h5/")
    assert any(row.startswith(label+" ") and "rc=33" in row for row in read("status").splitlines())
    expect(label+".log",released)
expect("M954object-private.log","CACHE private OK shared rejected 95","CACHE isolated close OK")
expect("M954object-map.log","CACHE private OK shared bidirectional OK","CACHE isolated close OK")
expect("M954L.log","LEASE rounds=16 failed=1/1/0/0 retried=1/0/0/1 final=0/0/0/0 OK")
expect("M954N.log",negative)
expect("M954V90.log","V90 PASS exclusive=12 seek=12 unlink=12 reuse=12")
expect("M954GP90.log","PATH full residual=0","PATH faults recovery OK")
expect("M954Cap90.log","CAP ENOSPC=128 EFBIG=2 recovery OK")
expect("Trace954M954N.log",negative)
assert "Found device: Block" not in read("Trace954M954N.log")
assert re.sub(r"0x[0-9a-f]+","PTR",read("Trace954M954N.trace")).splitlines()==silent
expect("SQL.out","PASS sqlite-speedtest")
expect("SQL.serial","Verification Hash: 111130 1e792c9db61996c477b8ab5ce2d690052e8dae74824a430a","SQLITE_BENCH_END 0",released)
expect("Ng.out","Concurrency Level:      20","Complete requests:      1000","Failed requests:        0","post-load content verified","PASS nginx")
expect("Quit.out","new connection denied during drain","in-flight response verified","nginx shutdown verified","PASS nginx")
expect("Redis.out","post-load content verified","redis shutdown verified","PASS redis")
for name in ("Aof","Rdb"):
    expect(name+".out","PASS "+name.lower()+" serial")
    expect(name+"--restart.out","GET h95","42","PASS "+name.lower()+" restart")
    expect(name+".restart","EXT2 final owner finished",released)
    fsck(name)
for symbol in ("CacheLease","aster_vfs::cache::acquire","flush_page"):
    assert symbol in read("M954object-map.symbols")
    assert symbol not in read("M954object-private.symbols")
assert "shared-page-cache" not in read("matrix/object-private.features")
assert "shared-page-cache" in read("matrix/object-map.features")
for mode in ("object-file","object-private","object-map","nginx","redis"):
    assert "aster-ext2 " not in read("matrix/"+mode+".tree")
assert "aster-open-file " not in read("matrix/redis.tree")
matrix=[line for line in read("matrix.out").splitlines() if line.strip()!="Blocking waiting for file lock on package cache"]
assert len(matrix)==len(set(matrix))==54
assert sum(line.startswith("PASS ") for line in matrix)==32
assert sum(line.startswith("REJECT ") for line in matrix)==22
for line in matrix:
    key=line.split()[1]
    if line.startswith("PASS "):
        expect("matrix/"+key+".check","Finished")
        assert read("matrix/"+key+".features") and read("matrix/"+key+".tree")
    else:
        expect("matrix/reject-"+key+".log","error:")
expect("matrix.out","REJECT shared-page-cache,disk-file","REJECT ram-file,disk-file","REJECT file-service,file-map")
source={path.split("guest/src/")[-1]:digest for digest,path in
        (s.split() for s in read("source.sha").splitlines()) if "guest/src/" in path}
samples=read("guest.sha").splitlines()
assert len(samples)==len(set(samples))==39
for row in samples:
    digest,path=row.split()
    assert source[path.split("guest/src/")[1]]==digest
print("H9.5-03 verified",len(files),"files")
