# SPDX-License-Identifier: MPL-2.0
"""Use a private in-memory copy of the 24 MiB test disk and a local Unix socket."""
import socket, struct, subprocess as sp, sys, tempfile, time
from pathlib import Path

import re
phase, iso, base, label = sys.argv[1:]
assert phase in ("data","inode","flush","clean") and __debug__
data = bytearray(Path(base).read_bytes())
assert len(data) == 24*1024*1024
def query(cmd):
    return sp.check_output(["debugfs","-R",cmd+" /check",base],text=True)
file_block = int(query("blocks").strip())
inode_block = int(re.search(r"located at block (\d+)", query("imap")).group(1))
print("targets",file_block,inode_block,flush=True)
serial = Path("log",label+".log")
assert not serial.exists()
with tempfile.TemporaryDirectory() as tmp, socket.socket(socket.AF_UNIX) as server:
    sock = tmp+"/disk"
    server.bind(sock)
    server.listen(1)
    server.settimeout(20)
    drive = ["-drive",f"file=nbd:unix:{sock},format=raw,if=none,id=data,cache=none"]
    if iso=="linux":
        cmd=["qemu-system-x86_64","-machine","q35,accel=kvm","-cpu","host",
             "-smp","1","-m","4G","-kernel","H952/linux.kernel","-initrd","Linux952.gz",
             "-append","console=ttyS0 rdinit=/init panic=1","-display","none","-nic","none",
             "-monitor","none","-serial","file:"+str(serial),"-no-reboot"] + drive + [
             "-device","virtio-blk-pci,drive=data,disable-legacy=on"]
    else:
        cmd=["bash","retry95.sh",label,"h5/"+iso,"1",
             "-device","intel-iommu,intremap=on,device-iotlb=on"] + drive + [
             "-device","virtio-blk-pci,drive=data,disable-legacy=on,iommu_platform=on,ats=on"]
    proc=sp.Popen(cmd)
    active = injected = captured = False
    deadline = time.monotonic()+80
    with server.accept()[0] as c:
        c.sendall(struct.pack(">8sQQI124x", b"NBDMAGIC",0x420281861253,len(data),5))
        while True:
            c.settimeout(max(.1,deadline-time.monotonic()))
            h = c.recv(28,socket.MSG_WAITALL)
            if not h:
                break
            magic,op,tag,pos,n = struct.unpack(">IIQQI",h)
            assert magic == 0x25609513 and pos+n<=len(data)
            if op==2:
                break
            if op==0:
                c.sendall(struct.pack(">IIQ",0x67446698,0,tag)+data[pos:pos+n])
                continue
            if op==1:
                buf=c.recv(n,socket.MSG_WAITALL)
                assert len(buf)==n
                kind = "other"
                if pos <= file_block*4096 < pos+n:
                    active = True
                    kind = "data"
                elif pos <= inode_block*4096 < pos+n:
                    kind = "inode"
            else:
                assert op==3 and n==0
                kind = "flush"
            error = 5 if active and not injected and phase == kind else 0
            injected |= bool(error)
            print("NBD",kind,pos,n,"errno",error,flush=True)
            if not error and op==1:
                data[pos:pos+n]=buf
            if active and not captured and kind=="flush" and not error:
                # Preserve the actual metadata bytes at the first successful
                # barrier, before later sync or unmount could mask a failure.
                block = inode_block*4096
                Path("H953",label+".inode").write_bytes(data[block:block+4096])
                captured = True
            c.sendall(struct.pack(">IIQ",0x67446698,error,tag))
    assert proc.wait(timeout=15)==0 and active and (phase=="clean" or injected)
    Path("H953",label+".raw").write_bytes(data)
    print("file byte",data[4096*file_block])
    log=serial.read_bytes()
    if b"SYNC " in log:
        assert captured and b"SYNC closed OK" in log and b"HS EXIT 0" in log
    else:
        assert b"WB first=" in log
