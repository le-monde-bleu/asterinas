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
p.add_argument("mode", choices=["disk", "full", "speed", "lifetime", "withdraw", "reopen", "network", "shutdown", "graceful", "ram"])
p.add_argument("out", type=pathlib.Path)
p.add_argument("--reuse-disk", type=pathlib.Path)
p.add_argument("--cpus", type=int, default=1)
p.add_argument("--firmware", default="/root/ovmf/release/OVMF.fd")
a = p.parse_args()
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
disk = a.mode in ("disk", "full", "speed", "lifetime", "withdraw", "reopen")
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
    if a.mode == "reopen":
        assert a.reuse_disk is not None
        raw.write_bytes(a.reuse_disk.read_bytes())
    else:
        with raw.open("xb") as f:
            f.truncate((2 if a.mode=="full" else 24)*1024*1024)
        sp.run(["mke2fs","-q","-t","ext2","-b","4096","-I","128","-O","none,filetype",str(raw)],check=True)
    print("initial",hashlib.sha256(raw.read_bytes()).hexdigest())
    cmd += ["-drive",f"file={raw},format=raw,if=none,id=data,cache=none,aio=threads",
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
        if a.mode!="network":
            code=vm.wait(timeout=230 if disk else 45)
            print("exit",code)
            assert code==33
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
if disk:
    if a.mode in ("full", "speed"):
        marker = "EXT2 ENOSPC recovered" if a.mode == "full" else "H44 integrity ok"
        assert log.index(marker) < log.index("EXT2 final owner finished")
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
