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
a = p.parse_args()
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


def benchmark():
    if a.app == "nginx":
        args = ["ab", "-n", str(a.n), "-c", str(a.c)] + (["-k"] if a.keep else [])
        args += [f"http://{host}:{port}/index.html"]
    else:
        args = ["redis-benchmark", "-h", host, "-p", str(port), "-n", str(a.n), "-c",
                str(a.c), "-t", "set,get", "--csv"]
    print(args, flush=True)
    r = sp.run(args, timeout=180, capture_output=True, text=True)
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
