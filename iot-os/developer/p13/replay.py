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


sys.path.insert(0, str(root / "tests"))
from m2_public import udp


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
        subprocess.run(
            [sys.executable, "-B", root / "tests" / script, d, "kernel"], check=True
        )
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
                assert b.batch(board.message(5), board.message(6)) == [
                    b"",
                    board.message(7),
                ]
            elif role == "gateway":
                delays = []
                for i in range(32):
                    before = clock()
                    assert b.batch(board.request(i)) == [board.response(i)]
                    delays.append(clock() - before)
                (d / "roundtrip-ns.txt").write_text("".join(f"{t}\n" for t in delays))
            else:
                udp(
                    port,
                    d,
                    arch,
                    json.loads(
                        (
                            root / "applications/industrial-gateway/vectors.json"
                        ).read_text()
                    ),
                )
            b.proc.stdin.write(b"\0")
        b.marker(b"IOT DONE")
        assert b.proc.wait(timeout=60) == board.SUCCESS
        log = b.log.decode(errors="replace")
        for mark in {
            "switch": ["EXT OUTPUT [4096,", "finalized=2"],
            "temperature": [
                "EXT OUTPUT [29, 1030, 3200, 2028]",
                "IOT EVENT count=4 period=3",
            ],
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
