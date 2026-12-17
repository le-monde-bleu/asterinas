# SPDX-License-Identifier: MPL-2.0
"""Exercise one static service on Linux or in an isolated user-network guest."""
import argparse
import csv
import hashlib
import http.client
from pathlib import Path
import re
import socket
import subprocess as sp
import time

p = argparse.ArgumentParser()
p.add_argument("app", choices=["nginx", "redis", "sqlite-speedtest"])
p.add_argument("image", type=Path, help="static ELF on Linux, boot ISO otherwise")
p.add_argument("out", type=Path)
p.add_argument("--linux", action="store_true")
p.add_argument("-n", type=int, default=1000)
p.add_argument("-c", type=int, default=10)
p.add_argument("--keep", action="store_true")
p.add_argument("--tap", action="store_true", help="create tap0 inside a new isolated network namespace")
p.add_argument("--quit-check", action="store_true", help="requires nginx-quit-check image and --tap")
a = p.parse_args()
if a.tap and (a.linux or a.app == "sqlite-speedtest"):
    p.error("--tap requires a network guest")
if a.quit_check and not (a.tap and a.app == "nginx"):
    p.error("--quit-check needs nginx --tap")
if a.tap:
    import os
    os.unshare(os.CLONE_NEWNET)
    for args in ("link set lo up", "tuntap add tap0 mode tap", "addr add 10.0.2.2/24 dev tap0",
                 "link set tap0 up"):
        sp.run(["ip", *args.split()], check=True)
if not __debug__ or not 1 <= a.c <= a.n:
    p.error("use assertions and 1 <= clients <= requests")
out = a.out.resolve()
out.mkdir()
image = str(a.image.resolve(strict=True))
print(a.app, hashlib.sha256(a.image.read_bytes()).hexdigest(), flush=True)
host = "127.0.0.1"
with socket.socket() as s:
    s.bind((host, 0))
    port = s.getsockname()[1]
serial = out / "serial"
sqlite = a.app == "sqlite-speedtest"
if a.linux:
    if sqlite:
        cmd = [image, "1", "65536", str(out / "probe.db")]
    elif a.app == "nginx":
        conf = Path(__file__).resolve().parents[2] / "ports/memcached/guest/nginx.conf"
        (out / "nginx.conf").write_text(conf.read_text().replace("/volume", str(out))
                                        .replace("10.0.2.15:8080", f"{host}:{port}"))
        (out / "index.html").write_bytes(b"N" * 32768)
        cmd = [image, "-c", str(out / "nginx.conf")]
    else:
        cmd = [image, "--bind", host, "--port", str(port), "--save", "", "--appendonly", "no",
               "--maxclients", "128"]
else:
    cmd = ["qemu-system-x86_64", "-machine", "q35,accel=kvm,kernel-irqchip=split",
           "-cpu", "host", "-m", "4G", "-smp", "1", "-bios", "/root/ovmf/release/OVMF.fd",
           "-display", "none", "-monitor", "none", "-no-reboot", "-serial", f"file:{serial}",
           "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04", "-cdrom", image]
    if sqlite:
        cmd += ["-nic", "none"]
    else:
        service = 8080 if a.app == "nginx" else 6379
        cmd += ["-device", "intel-iommu,intremap=on,device-iotlb=on",
                "-netdev", f"user,id=n0,restrict=on,hostfwd=tcp:{host}:{port}-10.0.2.15:{service}",
                "-device", "virtio-net-pci,netdev=n0,disable-legacy=on,iommu_platform=on,ats=on"]
        if a.tap:
            host, port = "10.0.2.15", service
            cmd[cmd.index("-netdev")+1] = "tap,id=n0,ifname=tap0,script=no,downscript=no,vhost=off"
print(cmd, flush=True)


def probe():
    if a.app == "nginx":
        conn = http.client.HTTPConnection(host, port, timeout=5)
        try:
            conn.request("GET", "/index.html")
            response = conn.getresponse()
            assert response.status == 200 and response.read() == b"N" * 32768
        finally:
            conn.close()
    else:
        with socket.create_connection((host, port), timeout=5) as sock, sock.makefile("rb") as stream:
            sock.sendall(b"PING\r\nSET libos-check value\r\nGET libos-check\r\nDEL libos-check\r\n")
            expected = b"+PONG\r\n+OK\r\n$5\r\nvalue\r\n:1\r\n"
            assert stream.read(len(expected)) == expected


def negative_probe():
    if a.app == "nginx":
        conn = http.client.HTTPConnection(host, port, timeout=5)
        try:
            conn.request("GET", "/nginx.conf")
            response = conn.getresponse()
            assert response.status == 403 and b"daemon off" not in response.read()
        finally:
            conn.close()
    else:
        with socket.create_connection((host, port), timeout=5) as sock, sock.makefile("rb") as stream:
            sock.sendall(b"GET libos-check\r\nGET\r\nPING\r\n")
            assert stream.readline() == b"$-1\r\n"
            assert stream.readline().startswith(b"-ERR ")
            assert stream.readline() == b"+PONG\r\n"
    print("negative path verified", flush=True)


def quit_check(vm):
    def wait_for(marker):
        for _ in range(250):
            if serial.exists() and marker in serial.read_bytes():
                return
            assert vm.poll() is None
            time.sleep(.05)
        raise RuntimeError(marker)

    wait_for(b"event method")
    with socket.create_connection((host, port), timeout=5) as client:
        client.sendall(b"GET /index.html HTTP/1.1\r\nHost: test\r\nConnection: keep-alive\r\n")
        wait_for(b"DRAIN listener retired")
        try:
            with socket.create_connection((host, port), timeout=1):
                raise AssertionError("listener still open")
        except (ConnectionRefusedError, TimeoutError):
            print("new connection denied during drain", flush=True)
        client.sendall(b"\r\n")
        with http.client.HTTPResponse(client) as response:
            assert response.begin() is None
            assert response.status == 200 and response.read() == b"N"*32768
        assert vm.poll() is None and b"streams=0" not in serial.read_bytes()
        print("in-flight response verified", flush=True)
    rc = vm.wait(timeout=15)
    log = serial.read_text(errors="replace")
    assert rc == 33, rc
    assert "DRAIN streams=0 QUIT rc=0" in log and "signal 3 (SIGQUIT)" in log
    assert "SMP released space=true threads=true" in log
    print("nginx shutdown verified", flush=True)


def benchmark():
    if a.app == "nginx":
        args = ["ab", "-n", str(a.n), "-c", str(a.c)] + (["-k"] if a.keep else [])
        args += [f"http://{host}:{port}/index.html"]
    else:
        args = ["redis-benchmark", "-h", host, "-p", str(port), "-n", str(a.n), "-c",
                str(a.c), "-t", "set,get", "--csv"]
    print(args, flush=True)
    def counters():
        lines = Path("/proc/net/netstat").read_text().splitlines()
        i = next(i for i, line in enumerate(lines) if line.startswith("TcpExt:"))
        stats = dict(zip(lines[i].split(), lines[i+1].split()))
        return [int(stats[k]) for k in ("ListenOverflows", "ListenDrops")]

    before = counters()
    try:
        r = sp.run(args, timeout=180, capture_output=True, text=True)
    finally:
        print("netns ListenOverflows ListenDrops", *[x-y for x, y in zip(counters(), before)], flush=True)
    print(r.stdout, r.stderr, flush=True)
    r.check_returncode()
    if a.app == "nginx":
        for key, value in [("Complete requests", a.n), ("Failed requests", 0),
                           ("Document Length", "32768 bytes"), ("HTML transferred", a.n * 32768)]:
            assert re.search(rf"^{key}:\s+{value}(?: bytes)?\s*$", r.stdout, re.M), key
        assert "Non-2xx responses:" not in r.stdout
        if a.keep:
            assert re.search(rf"^Keep-Alive requests:\s+{a.n}\s*$", r.stdout, re.M)
    else:
        rows = [row for row in csv.reader(r.stdout.splitlines()) if row and row[0] in ("SET", "GET")]
        if a.tap:
            assert all(0 < float(row[-1]) < 1000 for row in rows), rows
        assert [row[0] for row in rows] == ["SET", "GET"] and all(float(row[1]) > 0 for row in rows)


with (serial if a.linux else out / "monitor").open("wb") as capture:
    vm = sp.Popen(cmd, cwd=out, stdout=capture, stderr=sp.STDOUT)
    try:
        if sqlite:
            rc = vm.wait(timeout=150)
            log = serial.read_text(errors="replace")
            assert rc == (0 if a.linux else 33), rc
            assert "SQLITE_BENCH_BEGIN 1 65536 " in log and "SQLITE_BENCH_END 0 " in log
            assert "Verification Hash: 111130 1e792c9db61996c477b8ab5ce2d690052e8dae74824a430a" in log
        elif a.quit_check:
            quit_check(vm)
        else:
            for i in range(50):
                assert vm.poll() is None, vm.returncode
                time.sleep(.25)
                if not a.linux and (not serial.exists() or
                                    not any(x in serial.read_bytes() for x in (b"event method", b"Ready to accept"))):
                    if i < 28:
                        continue
                try:
                    probe()
                    break
                except (OSError, http.client.HTTPException):
                    continue
            else:
                raise RuntimeError("service did not become ready")
            print("content verified", flush=True)
            negative_probe()
            benchmark()
            probe()
            print("post-load content verified", flush=True)
            if a.app == "redis":
                with socket.create_connection((host, port), timeout=5) as sock:
                    sock.sendall(b"SHUTDOWN NOSAVE\r\n")
                    rc = vm.wait(timeout=15)
                assert rc == (0 if a.linux else 33), rc
                if not a.linux:
                    assert "SMP released space=true threads=true" in serial.read_text(errors="replace")
                print("redis shutdown verified", flush=True)
    finally:
        if vm.poll() is None:
            vm.terminate()
            try:
                vm.wait(timeout=5)
            except sp.TimeoutExpired:
                vm.kill()
                vm.wait()
print("PASS", a.app)
