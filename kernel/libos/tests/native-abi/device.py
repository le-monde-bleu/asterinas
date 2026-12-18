# SPDX-License-Identifier: MPL-2.0
"""Isolated QEMU VT-d smoke. Supply an ISO, a mode and a fresh directory."""
import argparse
import pathlib
import socket
import subprocess as sp
import time
import hashlib

p = argparse.ArgumentParser()
p.add_argument("iso", type=pathlib.Path)
p.add_argument("mode", choices=["disk", "mapping63", "alias48", "storage95", "write50", "path49", "open48", "prefix48", "locks", "close", "race", "crash", "recover", "fault", "full", "speed", "lifetime", "withdraw", "reopen", "network", "shutdown", "graceful", "ram"])
p.add_argument("out", type=pathlib.Path)
p.add_argument("--reuse-disk", type=pathlib.Path)
p.add_argument("--failure", choices=["data","inode","flush"],default="data")
p.add_argument("--cpus", type=int, default=1)
p.add_argument("--firmware", default="/root/ovmf/release/OVMF.fd")
p.add_argument("--expect-storage-error",type=int,choices=(-5,-22),
               help="verify a rejected recovery mount before any user task")
a = p.parse_args()
if a.expect_storage_error and a.mode!="recover":
    p.error("storage rejection is only valid for a recovery clone")
d = a.out
d.mkdir()
serial = d/"serial"
print("image", a.iso, hashlib.sha256(a.iso.read_bytes()).hexdigest(), flush=True)
cmd = ["qemu-system-x86_64", "-machine", "q35,accel=kvm,kernel-irqchip=split",
       "-cpu","host","-m","4G","-smp",str(a.cpus),"-bios",a.firmware,
       "-device","intel-iommu,intremap=on,device-iotlb=on",
       "-device","ioh3420,id=pcie.0,chassis=1","-display","none",
       "-monitor","none","-no-reboot","-serial","file:"+str(serial),
       "-device","isa-debug-exit,iobase=0xf4,iosize=0x04","-cdrom",str(a.iso)]
disk = a.mode in ("disk", "mapping63", "alias48", "storage95", "write50", "path49", "open48", "prefix48", "locks", "close", "race", "crash", "recover", "fault", "full", "speed", "lifetime", "withdraw", "reopen")
net = not disk and a.mode != "ram"
if net:
    with socket.socket() as r:
        r.bind(("127.0.0.1",0))
        port = r.getsockname()[1]
    cmd += ["-netdev",f"user,id=n0,restrict=on,hostfwd=tcp:127.0.0.1:{port}-10.0.2.15:11211",
            "-device","virtio-net-pci,netdev=n0,disable-legacy=on,iommu_platform=on,ats=on"]
else:
    cmd += ["-nic","none"]
if disk:
    raw = d/"test.raw"
    if a.mode in ("reopen","recover"):
        assert a.reuse_disk is not None
        raw.write_bytes(a.reuse_disk.read_bytes())
    else:
        with raw.open("xb") as f:
            f.truncate((2 if a.mode=="full" else 24)*1024*1024)
        sp.run(["mke2fs","-q","-t","ext2","-b","4096","-I","128","-O","none,filetype",str(raw)],check=True)
    backend=str(raw)
    if a.mode=="fault":
        seed=d/"seed"
        seed.write_bytes(b"A"*4096)
        sp.run(["debugfs","-w","-R",f"write {seed} /check-journal",str(raw)],check=True)
        block=int(sp.check_output(["debugfs","-R","blocks /check-journal",str(raw)]))
        config=d/"failure.conf"
        event="write_aio"
        if a.failure=="inode":
            location=sp.check_output(["debugfs","-R","imap /check-journal",str(raw)],text=True)
            block=int(location.split("located at block ")[1].split(",")[0])
        elif a.failure=="flush":
            event="flush_to_disk"
        sector="" if a.failure=="flush" else f'sector = "{block*8}"\n'
        config.write_text(f'[inject-error]\nevent = "{event}"\n{sector}errno = "5"\nonce = "on"\n')
        print("failure",a.failure,config.read_text(),flush=True)
        backend=f"blkdebug:{config}:{raw}"
    print("initial",hashlib.sha256(raw.read_bytes()).hexdigest())
    cmd += ["-drive",f"file={backend},format=raw,if=none,id=data,cache=none,aio=threads",
            "-device","virtio-blk-pci,drive=data,disable-legacy=on,iommu_platform=on,ats=on"]
print(cmd,flush=True)
with sp.Popen(cmd) as vm:
    try:
        if net:
            for _ in range(200):
                if vm.poll() is not None:
                    raise RuntimeError("VM exited before readiness")
                try:
                    s=socket.create_connection(("127.0.0.1",port),1)
                    s.settimeout(2)
                    s.sendall(b"version\r\n")
                    reply=s.makefile("rb")
                    version=reply.readline()
                    if version.startswith(b"VERSION"):
                        break
                except OSError:
                    pass
                time.sleep(.1)
            else:
                raise TimeoutError("Memcached not ready")
            s.sendall(b"set key 0 0 3\r\nabc\r\nget key\r\n")
            response=[reply.readline() for _ in range(4)]
            print(version,response,flush=True)
            assert response==[b"STORED\r\n",b"VALUE key 0 3\r\n",b"abc\r\n",b"END\r\n"]
            if a.mode!="network":
                s.sendall(b"shutdown graceful\r\n" if a.mode=="graceful" else b"shutdown\r\n")
            reply.close()
            s.close()
        if a.mode=="crash":
            for _ in range(1800):
                if vm.poll() is not None:
                    raise RuntimeError("early exit")
                if serial.exists() and b"CUT HERE" in serial.read_bytes():
                    vm.kill()
                    assert vm.wait(timeout=10)==-9
                    break
                time.sleep(.05)
            else:
                raise TimeoutError("no cut point")
        elif a.mode!="network":
            code=vm.wait(timeout=230 if disk else 45)
            print("exit",code)
            assert code==(65 if a.mode=="fault" or a.expect_storage_error else 33)
    finally:
        if vm.poll() is None:
            vm.terminate()
            try:
                vm.wait(timeout=4)
            except sp.TimeoutExpired:
                vm.kill()
log=serial.read_text(errors="replace")
assert "panic" not in log.lower()
for marker in ("DMA remapping enabled","Interrupt remapping enabled"):
    assert marker in log, marker
if a.expect_storage_error:
    assert f"guest storage rejected: {a.expect_storage_error}" in log
    assert "TASK begin" not in log and "EXT2 final owner" not in log
    assert raw.read_bytes()==a.reuse_disk.read_bytes(), "rejected mount changed the clone"
    print("PASS rejected",a.expect_storage_error)
    raise SystemExit(0)
if disk:
    if a.mode=="crash":
        assert "EXT2 final owner" not in log
        print("cut", hashlib.sha256(raw.read_bytes()).hexdigest())
        print("PASS crash")
        raise SystemExit(0)
    if a.mode=="fault":
        assert "IoError" in log and "RETRY result=-1 errno=5" in log
        assert log.index("WRITEBACK error OK") < log.index("SQLite ext2 shutdown failed: -5")
        assert "EXT2 final owner finished" not in log
        state=sp.check_output(["dumpe2fs","-h",str(raw)],text=True)
        assert any(line.startswith("Filesystem state:") and "not clean" in line for line in state.splitlines())
        print("unclean after EIO")
    elif a.mode == "storage95":
        assert "STORAGE FAIL" not in log
        assert log.index("RDB replacement OK") < log.index("AOF append replay OK")
        assert log.index("AOF append replay OK") < log.index("EXT2 final owner finished")
        assert log.count("EXT2 final owner finished") == 1
        assert "SMP released space=true threads=true" in log
    elif a.mode == "write50":
        assert "WRITE FAIL" not in log
        assert "WRITE two writers truncate reuse last-close OK" in log
        assert "WRITE full data directory volume OK" in log
        assert "WRITE negative=22 invalid-fd-negative=22" in log
        assert log.index("WRITE boundaries OK") < log.index("EXT2 final owner finished")
        assert log.count("EXT2 final owner finished")==1
        assert "SMP released space=true threads=true" in log
        for name, expected in (("shared50",b"Ab\x00\x00T"),("reuse50",b"N")):
            data=sp.check_output(["debugfs","-R","cat /"+name,str(raw)])
            assert data==expected,(name,data)
            stat=sp.check_output(["debugfs","-R","stat /"+name,str(raw)],text=True)
            assert "Mode:  0600" in stat and "Links: 1" in stat,stat
            print(name,data.hex(),stat,flush=True)
    elif a.mode == "alias48":
        assert log.count("ALIAS resumed old handle") == 1
        assert log.index("ALIAS old=BAC new=N! OK") < log.index("EXT2 final owner finished")
        assert log.count("EXT2 final owner finished") == 1
        assert "SMP released space=true threads=true" in log
    elif a.mode in ("path49", "open48", "prefix48"):
        if a.mode == "path49":
            assert "PATH owner close reopen OK" in log
            assert "PATH full residual=0" in log
            assert "PATH FAIL" not in log
            marker = "PATH ranges stat rollback OK"
        elif a.mode == "open48":
            assert "OPEN identity rights zero EOF OK" in log
            assert "OPEN threads 32+32 OK" in log
            assert "OPEN cross-read=2 errno=0" in log
            assert "OPEN cross-write=2 errno=0" in log
            marker = "OPEN progress OK"
        else:
            marker = "PREFIX progress size OK"
        assert log.index(marker) < log.index("EXT2 final owner finished")
        assert log.count("EXT2 final owner finished") == 1
        assert "SMP released space=true threads=true" in log
    elif a.mode == "locks":
        for step in range(1, 8):
            assert log.count(f"LOCK free step={step}") == 1
        assert "LOCK FAIL" not in log and "LOCK barrier timeout" not in log
        assert log.count("LOCK result=") == 7
        marker = "LOCK reservation vector ctl snapshot select sync stat OK"
        assert log.index(marker) < log.index("EXT2 final owner finished")
        assert log.count("EXT2 final owner finished") == 1
        assert "SMP released space=true threads=true" in log
    elif a.mode == "close":
        assert log.count("CLOSE injected EIO after contention") == 1
        assert log.index("CLOSE reinstalled same handle") < log.index("CLOSE stale ticket rejected")
        assert log.count("CLOSE rollback retry reuse epoll OK") == 1
        assert "CLOSE errno=5,9" in log or "CLOSE errno=9,5" in log
        assert log.index("CLOSE rollback retry reuse epoll OK") < log.index("EXT2 final owner finished")
        assert log.count("EXT2 final owner finished") == 1
        assert "SMP released space=true threads=true" in log
    elif a.mode in ("race","recover"):
        marker={"race":"RACE identity OK","recover":"RECOVER integrity OK"}[a.mode]
        assert log.index(marker)<log.index("EXT2 final owner finished")
    elif a.mode in ("full", "speed"):
        marker = "EXT2 ENOSPC recovered" if a.mode == "full" else "H44 integrity ok"
        assert log.index(marker) < log.index("EXT2 final owner finished")
    elif a.mode == "mapping63":
        assert "VM FAIL" not in log and "VM private offset OK" in log
        assert log.index("VM ext private OK") < log.index("EXT2 final owner finished")
        assert log.count("EXT2 final owner finished") == 1
        assert "SMP released space=true threads=true" in log
    elif a.mode == "lifetime":
        worker = log.index("MAIN EXIT worker memory=file=clock=ok")
        finish = log.index("EXT2 final owner finished")
        assert worker < finish < log.index("SMP released space=true threads=true")
    else:
        assert ("REOPEN_SQLITE_OK" if a.mode == "reopen" else "SQLITE_ELF_OK") in log
    if a.mode == "withdraw":
        assert log.count("BIO drained withdrawn=32 delivered=32 segments_released=64") == 1
        assert log.count("PROBE commit us=") == 21
    sp.run(["e2fsck","-fn",str(raw)],check=True)
if a.mode=="ram":
    assert "SUITE OK" in log or "FD IDENTITY OK" in log
print("PASS",a.mode)
