# SPDX-License-Identifier: MPL-2.0
"""Check explicit Redis modes with a new QEMU process on each run."""
import argparse
from pathlib import Path
import socket
import subprocess as sp
import time

p = argparse.ArgumentParser()
p.add_argument("mode", choices=["rdb", "aof", "none"])
p.add_argument("directory", type=Path)
p.add_argument("--boot", type=Path)
p.add_argument("--restart", action="store_true")
group = p.add_mutually_exclusive_group()
group.add_argument("--aof-error", action="store_true")
group.add_argument("--cut", action="store_true")
group.add_argument("--background", action="store_true")
group.add_argument("--save-error", choices=["full","data","replace"])
a = p.parse_args()
if a.aof_error and (a.mode != "aof" or a.restart):
    p.error("use a disposable copy with the default AOF directory")
if a.save_error and (a.mode != "rdb" or a.restart):
    p.error("use an existing disposable RDB copy for a save fault")
if a.restart and (a.cut or a.background):
    p.error("restart must observe the previous run without new writes")
if a.background and a.mode == "none":
    p.error("background operation requires persistence")
d = a.directory.resolve()
assert a.boot and __debug__
d.mkdir(exist_ok=True)
tag = "restart" if a.restart else "serial"
serial = d / tag
assert not serial.exists()
cmd = ["qemu-system-x86_64","-machine","q35,accel=kvm,kernel-irqchip=split","-cpu","host",
       "-m","4G","-smp","1","-bios","/root/ovmf/release/OVMF.fd","-display","none","-monitor","none",
       "-no-reboot","-serial",f"file:{serial}","-device","isa-debug-exit,iobase=0xf4,iosize=0x04",
       "-cdrom",str(a.boot),"-device","intel-iommu,intremap=on,device-iotlb=on"]
if a.mode != "none":
    disk = d / "test.raw"
    if not a.restart and not a.save_error and not a.aof_error:
        with disk.open("xb") as f:
            f.truncate(24*1024*1024)
        sp.run(["mke2fs","-q","-t","ext2","-b","4096","-I","128","-O","none,filetype",disk],check=True)
    backend=str(disk)
    if a.aof_error or a.save_error in ("data","replace"):
        # Use a disposable copy. The fixture has a 4 KiB Ext2 block size.
        # A preexisting snapshot and temp inode allow a directory-only fault.
        query = "ffb" if a.save_error=="data" else "blocks /"
        if a.aof_error:
            query = "blocks /appendonlydir/appendonly.aof.1.incr.aof"
        block=int(sp.check_output(["debugfs","-R",query,disk],text=True).split()[-1])
        config=d/"injection.conf"
        config.write_text(f'[inject-error]\nevent = "write_aio"\nsector = "{8*block}"\nerrno = "5"\nonce = "on"\n')
        backend=f"blkdebug:{config}:{disk}"
    cmd += ["-drive",f"file={backend},format=raw,if=none,id=d0,cache=none,aio=threads",
            "-device","virtio-blk-pci,drive=d0,disable-legacy=on,iommu_platform=on,ats=on"]
with socket.socket() as s:
    s.bind(("127.0.0.1",0))
    port=s.getsockname()[1]
cmd += ["-netdev",f"user,id=n0,restrict=on,hostfwd=tcp:127.0.0.1:{port}-10.0.2.15:6379",
        "-device","virtio-net-pci,netdev=n0,disable-legacy=on,iommu_platform=on,ats=on"]
print(cmd,flush=True)
vm=sp.Popen(cmd)
try:
    for i in range(1200):
        if vm.poll() is not None:
            raise RuntimeError("early exit")
        if serial.exists() and b"unsupported syscall" in serial.read_bytes():
            raise RuntimeError("unsupported syscall")
        if serial.exists() and b"Ready to accept connections" in serial.read_bytes():
            break
        time.sleep(.1)
    else:
        raise TimeoutError("Redis not ready")
    with socket.create_connection(("127.0.0.1",port),timeout=10) as s:
        buf=s.makefile("rb")
        def check(command, expected):
            s.sendall(command+b"\r\n")
            reply=buf.readline()
            if reply.startswith(b"$2\r\n"):
                reply+=buf.readline()
            print(command,reply,flush=True)
            assert reply == expected
        check(b"PING",b"+PONG\r\n")
        if a.aof_error:
            check(b"GET h95",b"$2\r\n42\r\n")
            s.sendall(b"SET h95 99\r\n")
            try:
                response = buf.readline()
            except ConnectionResetError:
                response = b""
            print("AOF failed write response", response, flush=True)
            assert not response or response.startswith(b"-")
            print("AOF no positive acknowledgment", flush=True)
            raise SystemExit()
        if a.save_error:
            check(b"GET h95",b"$2\r\n42\r\n")
            check(b"SET h95 99",b"+OK\r\n")
            s.sendall(b"SAVE\r\n")
            response=buf.readline()
            print("SAVE failure",a.save_error,response,flush=True)
            assert response.startswith(b"-")
            raise SystemExit()
        if not a.restart:
            check(b"SET h95 42",b"+OK\r\n")
            if a.mode=="rdb":
                check(b"SAVE",b"+OK\r\n")
        check(b"GET h95",b"$-1\r\n" if a.restart and a.mode=="none" else b"$2\r\n42\r\n")
        if a.background:
            command = b"BGSAVE" if a.mode == "rdb" else b"BGREWRITEAOF"
            print("issuing",command,flush=True)
            s.sendall(command+b"\r\n")
            response = buf.readline()
            print("background response",response,flush=True)
            assert response.startswith(b"-"), response
            check(b"PING",b"+PONG\r\n")
            check(b"GET h95",b"$2\r\n42\r\n")
            check(b"SET live 7",b"+OK\r\n")
            print("background rejected, parent accessible",flush=True)
        if a.cut:
            if a.mode == "rdb":
                check(b"SET h95 99",b"+OK\r\n")
            vm.kill()
            assert vm.wait(timeout=10)==-9
            print("CUT",a.mode,"after client acknowledgment")
            raise SystemExit()
        s.sendall(b"SHUTDOWN NOSAVE\r\n")
        assert vm.wait(timeout=35)==33
    assert b"SMP released space=true threads=true" in serial.read_bytes()
    print("PASS",a.mode,tag)
finally:
    if vm.poll() is None:
        vm.kill()
        vm.wait()
