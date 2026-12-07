# SPDX-License-Identifier: MPL-2.0
import hashlib, json, os, pathlib, socket, subprocess, sys, time

root = pathlib.Path(sys.argv[1])
with socket.socket() as sock:
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
tcg = "--tcg" in sys.argv
measure = "--measure" in sys.argv
if tcg and measure:
    raise SystemExit("--measure requires KVM vCPU accounting")
accelerator, cpu = ("tcg", "max") if tcg else ("kvm", "host")
args = [
    "qemu-system-x86_64", "-machine", f"q35,accel={accelerator}", "-cpu", cpu,
    "-bios", os.environ.get("OVMF_PATH", "/root/ovmf/release/OVMF.fd"), "-m", "1024M", "-smp", "1", "-name", "libos-redis,debug-threads=on",
    "-display", "none", "-monitor", "none", "-serial", "stdio", "-no-reboot",
    "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04",
    "-cdrom", str(root/"server-bundle/aster-libos-redis-osdk-bin.iso"), "-boot", "d",
    "-netdev", f"user,id=net0,hostfwd=tcp:127.0.0.1:{port}-:6379",
    "-device", "virtio-net-pci,netdev=net0,disable-legacy=on",
]
log = root/("redis-native-benchmark-serial.log" if measure else "server-guest-serial.log")
with log.open("wb") as out, subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT) as guest:
    try:
        deadline = time.monotonic() + 40
        while b"Ready to accept connections" not in log.read_bytes():
            if guest.poll() is not None or time.monotonic() >= deadline:
                raise RuntimeError("Redis guest has not reached ready state")
            time.sleep(.1)
        if tcg and b"LibOS q35 ACPI PM timer calibrated TSC" not in log.read_bytes():
            raise RuntimeError("build the TCG image with build.sh OUTPUT_DIR --tcg")
        target = ("127.0.0.1", port)
        with socket.create_connection(target, timeout=5) as client, client.makefile("rb") as wire:
            for cmd, expected in [(b"PING", b"+PONG\r\n"), (b"SET phase43 aster", b"+OK\r\n"), (b"GET phase43", b"$5\r\naster\r\n")]:
                client.sendall(cmd + b"\r\n")
                got = wire.read(len(expected))
                assert got == expected, (cmd, got)
        with socket.create_connection(target, timeout=5) as client, client.makefile("rb") as wire:
            client.sendall(b"GET phase43\r\n")
            assert wire.read(11) == b"$5\r\naster\r\n"
            client.sendall(b"PING\r\n")
            assert wire.readline() == b"+PONG\r\n"
        print("Redis QEMU guest passed PING, SET, GET, cross-client readback, and reconnect")
        def command(client, wire, *args):
            client.sendall((b"*%d\r\n" % len(args)) + b"".join(b"$%d\r\n" % len(x) + x + b"\r\n" for x in args))
            def read():
                line = wire.readline()
                if line[:1] == b"$":
                    size = int(line[1:])
                    return wire.read(size + 2)[:-2].decode()
                if line[:1] == b"*":
                    return [read() for _ in range(int(line[1:]))]
                if line[:1] in (b"+", b":"):
                    return line[1:].strip().decode()
                raise RuntimeError(line)
            return read()
        with socket.create_connection(target, timeout=5) as client, client.makefile("rb") as wire:
            assert command(client, wire, b"EVAL", b"local ok = pcall(function() error('test') end); if not ok then return 42 end", b"0") == "42"
            info = command(client, wire, b"INFO", b"server")
            assert "redis_version:8.8.0" in info
            expected = {"save": "", "appendonly": "no", "daemonize": "no", "io-threads": "1"}
            for key, value in expected.items():
                assert command(client, wire, b"CONFIG", b"GET", key.encode()) == [key, value]
            (root/"redis-native-version.json").write_text(json.dumps({"redis_version": "8.8.0", "effective_config": expected, "qemu": args, "lua_eval": 42}, indent=2)+"\n")
            if "--check-clock" in sys.argv:
                # Check deltas because this profile uses a fixed realtime epoch.
                assert command(client, wire, b"SET", b"clock-test", b"aster", b"PX", b"1200") == "OK"
                assert command(client, wire, b"EXISTS", b"clock-test") == "1"
                sec_before, usec_before = map(int, command(client, wire, b"TIME"))
                host_before = time.monotonic()
                time.sleep(2)
                sec_after, usec_after = map(int, command(client, wire, b"TIME"))
                host_elapsed = time.monotonic() - host_before
                guest_elapsed = (sec_after - sec_before) + (usec_after - usec_before) / 1e6
                assert 0.8 <= guest_elapsed / host_elapsed <= 1.2, (host_elapsed, guest_elapsed)
                assert command(client, wire, b"EXISTS", b"clock-test") == "0"
                print(f"Redis clock and TTL passed (host {host_elapsed:.3f} s, guest {guest_elapsed:.3f} s)", flush=True)
        print("Redis 8.8.0 runtime configuration and Lua EVAL validated", flush=True)
        if measure:
            def cpu():
                parts = pathlib.Path(f"/proc/{guest.pid}/task")
                selected, = [p for p in parts.iterdir() if "KVM" in (p/"comm").read_text()]
                fields = (selected/"stat").read_text().rsplit(")", 1)[1].split()
                return (int(fields[11])+int(fields[12])) / os.sysconf("SC_CLK_TCK")
            checker = str(pathlib.Path(__file__).resolve().parents[2] / "redis_workload_test.py")
            for name, n in [("preflight", 1000), ("formal", 100000)]:
                start = cpu()
                subprocess.run([sys.executable, checker, "--port", str(port), "--clients", "20",
                    "--requests", str(n), "--report", str(root/f"redis-native-{name}.json")], check=True, timeout=1800)
                (root/f"redis-native-{name}-vcpu.json").write_text(json.dumps({"vcpu_seconds": cpu() - start})+"\n")

    finally:
        if guest.poll() is None:
            guest.terminate()
            guest.wait(timeout=10)
