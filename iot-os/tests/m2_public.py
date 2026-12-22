# SPDX-License-Identifier: MPL-2.0
"""Standalone host protocol oracle. No private framework imports."""
import csv, json, os, select, socket, struct, subprocess, sys, time, tomllib
from pathlib import Path
from time import monotonic_ns as clock

if not __debug__:
    raise SystemExit("enable assertions")


def udp(port, d, arch, vectors, echo=False):
    rows = []
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.connect(("127.0.0.1", port))
        # On the ISA board the first send can produce ARP alone. Use a
        # short, non-request payload for address learning before measurement.
        if arch == "x86_64":
            s.send(b"arp")
            time.sleep(1)
        s.settimeout(6)

        def wave(entries):
            starts = {}
            for device, seq, value in entries:
                req = struct.pack("!2sBBII", b"GW", device, 1, seq, value)
                starts[req[:8]] = (clock(), value)
                s.send(req)
            answers = {}
            for _ in entries:
                try:
                    packet = s.recv(128)
                except TimeoutError:
                    # Preserve the failed wave without retrying or extending the timeout.
                    details = {
                        "arch": arch,
                        "completed": len(rows),
                        "wave": entries,
                        "unanswered": [key.hex() for key in starts],
                        "timeout_seconds": s.gettimeout(),
                    }
                    (d / "timeout.json").write_text(json.dumps(details, indent=2))
                    raise
                end = clock()
                assert len(packet) == 16
                start, value = starts.pop(packet[:8])
                _, device, kind, seq, status, lane, wait, reading = struct.unpack(
                    "!2sBBIBBHI", packet
                )
                assert kind == 1
                if status == 2:
                    assert lane == 255 and reading == 0
                else:
                    assert lane in (0, 1)
                if status <= 1:
                    assert reading == value and status == (
                        0 if echo else int(value >= 80)
                    )
                elif status != 2:
                    assert reading == 0
                rows.append([device, seq, value, status, lane, wait, end - start])
                answers[device, seq] = status
            assert not starts
            return answers

        if echo:
            assert wave([(0, 1, 95)])[0, 1] == 0
            return
        for device, seq, value, expect in vectors["requests"]:
            assert wave([(device, seq, value)])[device, seq] == expect
        for start in vectors["bursts"]:
            res = wave(
                [
                    (k % 3, k, 90 if k % 4 == 0 else 10)
                    for k in range(start, start + vectors["width"])
                ]
            )
            assert all(x in (0, 1, 2) for x in res.values())
        for device, seq, value, expect in vectors["recovery"]:
            assert wave([(device, seq, value)])[device, seq] == expect
    busy = sum(row[3] == 2 for row in rows)
    assert busy > 0 and {r[4] for r in rows} == {0, 1, 255}
    with (d / "packets.csv").open("w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow("device sequence reading status lane wait_ticks rtt_ns".split())
        w.writerows(rows)
    print("UDP", len(rows), "busy", busy, "timeouts", 0, flush=True)


def run(image, case, arch, d, vectors, *, peers=None, wall=False):
    d.mkdir(exist_ok=True, parents=True)
    qemu = {
        "riscv64": "qemu-system-riscv64 -machine virt -cpu rv64 -accel tcg",
        "aarch64": "qemu-system-aarch64 -machine virt,gic-version=3,highmem=off -cpu cortex-a72 -accel tcg -icount shift=2,sleep=off",
        "x86_64": "qemu-system-x86_64 -machine q35 -bios /root/ovmf/release/OVMF.fd -accel kvm -cpu host -device isa-debug-exit,iobase=0xf4,iosize=0x04",
    }[arch].split()
    if wall and arch == "aarch64":
        i = qemu.index("-icount")
        del qemu[i:i+2]
    qemu.extend(
        "-m 512M -smp 1 -display none -monitor none -serial stdio -no-reboot".split()
    )
    network = case in ("industrial-gateway", "udp")
    if network:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        nic = "ne2k_isa,iobase=0x300" if arch == "x86_64" else "ne2k_pci,addr=0x1"
        qemu += [
            "-netdev",
            f"user,id=n,hostfwd=udp:127.0.0.1:{port}-10.0.2.15:10086",
            "-device",
            nic + ",netdev=n,mac=52:54:00:12:34:56",
        ]
    else:
        qemu += ["-nic", "none"]
    qemu += ["-cdrom" if arch == "x86_64" else "-kernel", str(image)]
    (d / "qemu.json").write_text(json.dumps(qemu, indent=2) + "\n")
    proc = subprocess.Popen(
        qemu,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        bufsize=0,
    )
    log = bytearray()
    try:
        if network:
            deadline = time.monotonic() + 240
            while b"IOT READY datagram" not in log:
                assert select.select(
                    [proc.stdout], [], [], max(0, deadline - time.monotonic())
                )[0]
                chunk = os.read(proc.stdout.fileno(), 8192)
                assert chunk
                log.extend(chunk)
            udp(port, d, arch, vectors, case == "udp")
            if peers is not None:
                peers(port, d)
        try:
            log.extend(proc.communicate(bytes([0]) if network else None, timeout=240)[0])
        except subprocess.TimeoutExpired:
            # Preserve diagnostics even when communicate never returned.
            proc.kill()
            log.extend(proc.communicate()[0])
            raise
        assert (
            proc.returncode == (33 if arch == "x86_64" else 0) and b"IOT DONE" in log
        ), log[-600:]
        if not network:
            assert ("EXT OUTPUT " + str(vectors["expected"])).encode() in log, log[
                -600:
            ]
            if case == "temperature":
                assert b"IOT EVENT count=4 period=3" in log
        print("PASS", arch, case, flush=True)
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        if not proc.stdout.closed:
            log.extend(proc.stdout.read())
        (d / "run.uart").write_bytes(log)


if __name__ == "__main__":
    app, export, out = map(Path, sys.argv[1:])
    cfg = tomllib.loads((app / "system.toml").read_text())
    image = export / json.loads((export / "size.json").read_text())["image"]
    network = cfg["application"].get("worker")
    if "manifest" in cfg["application"]:
        network = (
            tomllib.loads((app / "app.toml").read_text())["app"]["model"] == "datagram"
        )
    name = "industrial-gateway" if network else "temperature"
    run(
        image,
        name,
        cfg["system"]["platform"],
        out,
        json.loads((app / "vectors.json").read_text()),
    )
