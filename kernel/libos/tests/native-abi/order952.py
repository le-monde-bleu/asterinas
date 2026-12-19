# SPDX-License-Identifier: MPL-2.0
"""Use a private in-memory copy of the 24 MiB test disk and a local Unix socket."""
import socket, struct, subprocess as sp, sys, tempfile, time
from pathlib import Path

order, iso, base, *extra = sys.argv[1:]
assert (not extra or (len(extra)==2 and extra[0]=="--ack" and extra[1].isalnum()))
ack = bool(extra)
assert order in ("01","10") and __debug__
data = bytearray(Path(base).read_bytes())
assert len(data) == 24*1024*1024
def offset(name):
    blocks = sp.check_output(["debugfs","-R","blocks /"+name,base]).split()
    assert len(blocks)==1
    return int(blocks[0])*4096
targets = [offset("check"),offset("other")]
assert targets[0]!=targets[1]
label = (extra[1] if ack else "Order952")+order
serial = Path("log",label+".log")
assert not serial.exists()
with tempfile.TemporaryDirectory() as tmp, socket.socket(socket.AF_UNIX) as server:
    sock = tmp+"/disk"
    server.bind(sock)
    server.listen(1)
    server.settimeout(20)
    proc = sp.Popen(["bash","retry95.sh",label,"h5/"+iso,"1",
        "-device","intel-iommu,intremap=on,device-iotlb=on",
        "-drive",f"file=nbd:unix:{sock},format=raw,if=none,id=data,cache=none",
        "-device","virtio-blk-pci,drive=data,disable-legacy=on,iommu_platform=on,ats=on"])
    pending = {}
    seen = set()
    deadline = time.monotonic()+70
    with server.accept()[0] as c:
        c.sendall(struct.pack(">8sQQI124x", b"NBDMAGIC",0x420281861253,len(data),5))
        waiting = None
        def reply(i):
            c.sendall(pending.pop(i))
            print("reply", i, "redirty", b"ORDER redirty" in serial.read_bytes(), flush=True)
        while True:
            if ack and pending:
                # Continue serving inode-table writes and flush while the
                # other data request is outstanding. Never sleep in reply().
                log = serial.read_bytes()
                if waiting is not None:
                    if time.monotonic()>until:
                        print("bounded release after 2s",waiting,flush=True)
                        reply(int(order[1]))
                        waiting=None
                    elif f"ORDER synced {waiting}".encode() in log:
                        print("observed sync", waiting, flush=True)
                        reply(int(order[1]))
                        waiting = None
                elif len(pending)==2 and b"ORDER redirty" in log:
                    until=time.monotonic()+2
                    waiting=int(order[0])
                    reply(waiting)
            elif pending and (time.monotonic() > limit or
                              len(pending)==2 and b"ORDER redirty" in serial.read_bytes()):
                for i in map(int,order):
                    if i in pending:
                        reply(i)
            assert time.monotonic()<deadline
            import select
            if not select.select([c],[],[],0.01)[0]:
                continue
            c.settimeout(10)
            h = c.recv(28,socket.MSG_WAITALL)
            if not h:
                break
            magic,op,tag,pos,n = struct.unpack(">IIQQI",h)
            assert magic == 0x25609513 and pos+n<=len(data)
            if op==2:
                break
            if ack and op in (1,3):
                print("device",op,pos,n,"pending",sorted(pending),flush=True)
            result = struct.pack(">IIQ",0x67446698,0,tag)
            if op==0:
                result += data[pos:pos+n]
            elif op==1:
                buf=c.recv(n,socket.MSG_WAITALL)
                assert len(buf)==n
                data[pos:pos+n]=buf
                if pos in targets:
                    i=targets.index(pos)
                    print("write",i,buf[:1],flush=True)
                    if i not in seen:
                        if not pending:
                            limit=time.monotonic()+1
                        seen.add(i)
                        pending[i]=result
                        continue
            else:
                assert op==3
            c.sendall(result)
    assert proc.wait(timeout=15)==0 and not pending and len(seen)==2
    Path("H953" if ack else "H952",label+".raw").write_bytes(data)
    print("final", [data[p:p+1] for p in targets])
    assert data[targets[0]:targets[0]+4096]==b"Z"+b"A"*4095
    assert data[targets[1]:targets[1]+4096]==b"B"*4096
    assert b"HS EXIT 0" in serial.read_bytes()
