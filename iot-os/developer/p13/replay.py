# SPDX-License-Identifier: MPL-2.0
"""Replay the developer systems and the matching manual image under QEMU."""
from pathlib import Path
import os, sys, json, struct, socket, time, subprocess, shutil, statistics, csv
from time import monotonic_ns as clock

arch, folder, frame = sys.argv[1:4]
out = Path(folder).resolve()
root = Path(frame).resolve()
os.environ.update(IOT_ARCH=arch)
if "--wall" not in sys.argv:
    os.environ["IOT_ARM_ICOUNT"] = "1"
else:
    os.environ.pop("IOT_ARM_ICOUNT", None)
sys.path.insert(0, str(root))
import board

if not __debug__:
    raise SystemExit("assertions required")
qemu = board.QEMU[:]


def udp(b, port, d):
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
                packet = s.recv(128)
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
                    assert reading == value and status == int(value >= 80)
                rows.append([device, seq, value, status, lane, wait, end - start])
                answers[device, seq] = status
            assert not starts
            return answers

        for device, seq, value, expect in [
            (0, 1, 79, 0),
            (1, 1, 80, 1),
            (2, 2, 93, 1),
            (2, 2, 93, 3),
            (2, 1, 10, 4),
            (3, 1, 9, 5),
            (1, 2, 200, 5),
            (1, 2, 20, 0),
        ]:
            assert wave([(device, seq, value)])[device, seq] == expect
        for start in range(10, 74, 16):
            res = wave([(k % 3, k, 90 if k % 4 == 0 else 10) for k in range(start, start + 16)])
            assert all(x in (0, 1, 2) for x in res.values())
        assert wave([(0, 100, 88)])[0, 100] == 1
        assert wave([(1, 101, 60)])[1, 101] == 0
    busy = sum(row[3] == 2 for row in rows)
    assert busy > 0 and {r[4] for r in rows} == {0, 1, 255}
    with (d / "packets.csv").open("w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow("device sequence reading status lane wait_ticks rtt_ns".split())
        w.writerows(rows)
    print("UDP", len(rows), "busy", busy, "timeouts", 0, flush=True)


def run(case):
    image_dir = out / case
    d = image_dir
    if "--wall" in sys.argv:
        d = image_dir / "wall"
        d.mkdir(exist_ok=True)
    board.OUT = image_dir
    board.QEMU[:] = qemu
    if case in ("S7", "S8"):
        script = "udp.py" if case == "S7" else "mixed.py"
        subprocess.run([sys.executable, "-B", root / "tests" / script, d, "kernel"], check=True)
        return
    if case == "industry":
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as tmp:
            tmp.bind(("127.0.0.1", 0))
            port = tmp.getsockname()[1]
        i = board.QEMU.index("-nic")
        board.QEMU[i : i + 2] = [
            "-object",
            f"filter-dump,id=c,netdev=n,file={d}/network.pcap",
            "-netdev",
            f"user,id=n,hostfwd=udp:127.0.0.1:{port}-10.0.2.15:10086",
            "-device",
            board.NIC,
        ]
    print("START", case, os.getloadavg(), time.time(), flush=True)
    (d / "qemu.json").write_text(json.dumps(board.QEMU) + "\n")
    b = board.Board("kernel")
    try:
        role = {
            "S1": "monitor",
            "S2": "monitor",
            "S3": "actuator",
            "S4": "actuator",
            "S5": "gateway",
            "S6": "gateway",
            "custom": "gateway",
            "manual": "gateway",
            "industry": "datagram",
        }.get(case)
        if role:
            b.marker(b"IOT READY " + role.encode())
            if role == "monitor":
                assert b.batch(board.message(3, 30), board.message(3, 29)) == [
                    b"",
                    board.message(5),
                ]
            elif role == "actuator":
                assert b.batch(board.message(5), board.message(6)) == [b"", board.message(7)]
            elif role == "gateway":
                delays = []
                for i in range(32):
                    before = clock()
                    assert b.batch(board.request(i)) == [board.response(i)]
                    delays.append(clock() - before)
                (d / "roundtrip-ns.txt").write_text("".join(f"{t}\n" for t in delays))
            else:
                udp(b, port, d)
            b.proc.stdin.write(b"\0")
        b.marker(b"IOT DONE")
        assert b.proc.wait(timeout=60) == board.SUCCESS
        log = b.log.decode(errors="replace")
        for mark in {
            "switch": ["EXT OUTPUT [4096,", "finalized=2"],
            "temperature": ["EXT OUTPUT [29, 1030, 3200, 2028]", "IOT EVENT count=4 period=3"],
            "extensions": [
                "EXT ORDER 231 finalized=3",
                "EXT LABEL 202",
                "offset=64",
                "EXT OUTPUT [10, 999]",
            ],
            "standard": [
                "EXT ORDER 321 finalized=3",
                "EXT LABEL 2",
                "offset=16",
                "EXT OUTPUT [6, 13]",
            ],
            "quantum": ["quantum=1", "EXT OUTPUT [1]", "EXT OUTPUT [42]"],
            "cooperative": ["quantum=0", "EXT OUTPUT [0]", "EXT OUTPUT [42]"],
            "manual": ["IOT PLACEMENT first=0"],
            "S6": ["IOT PLACEMENT first=0"],
            "custom": ["IOT PLACEMENT first=64"],
            "industry": ["IOT DATAGRAM handled="],
        }.get(case, []):
            assert mark in log, (mark, log[-670:])
    finally:
        if b.proc.poll() is None:
            b.proc.kill()
            b.proc.wait()
        (d / "run.uart").write_bytes(b.log)
    print("PASS", arch, case, flush=True)


for case in sys.argv[4:]:
    if not case.startswith("--"):
        run(case)
