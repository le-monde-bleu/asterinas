# SPDX-License-Identifier: MPL-2.0
"""Replay an overlapping Monitor trace on archived Tinkertoy Cortex-M3 images."""
import socket, struct, subprocess, sys, select, json, hashlib
from pathlib import Path

assert __debug__
repo, out = map(Path, sys.argv[1:3])
qemu = next(
    (repo / "target").glob("xpack-qemu-*/bin/qemu-system-arm.exe"), "qemu-system-arm"
)


def msg(k, n=0):
    return struct.pack("<HHI", 0x4657, k, n)


def read(s):
    data = b""
    while len(data) < 8:
        block = s.recv(8 - len(data))
        assert block, data
        data += block
    return data


def replay(image):
    with socket.socket() as server:
        server.bind(("127.0.0.1", 0))
        server.listen()
        server.settimeout(15)
        cmd = [
            str(qemu),
            "-M",
            "lm3s811evb",
            "-cpu",
            "cortex-m3",
            "-display",
            "none",
            "-monitor",
            "none",
            "-serial",
            "null",
            "-serial",
            "tcp:127.0.0.1:" + str(server.getsockname()[1]),
            "-kernel",
            str(image.relative_to(repo.resolve())),
        ]
        p = subprocess.Popen(cmd, cwd=repo, stdin=subprocess.DEVNULL)
        try:
            s, _ = server.accept()
            with s:
                s.settimeout(15)
                init = read(s)
                assert init[:4] == msg(0)[:4] and read(s) == msg(5), init
                frames = []
                for level, k in [(25, 0), (50, 0), (51, 6), (29, 5)]:
                    req = msg(3, level)
                    s.sendall(req)
                    if k:
                        ans = read(s)
                    else:
                        assert not select.select([s], [], [], 0.5)[0]
                        ans = b""
                    assert ans == (msg(k) if k else b""), (level, ans)
                    frames.append([req.hex(), ans.hex()])
                return dict(
                    image=image.name,
                    sha256=hashlib.sha256(image.read_bytes()).hexdigest(),
                    init=init.hex(),
                    frames=frames,
                )
        finally:
            if p.poll() is None:
                p.terminate()
            p.wait(timeout=10)


images = repo / "results/2026-12-17"
rows = [replay((images / (k + "-monitor.elf")).resolve()) for k in ["cpp", "rust"]]
assert rows[0]["frames"] == rows[1]["frames"]
for a in ["x86_64", "aarch64", "riscv64"]:
    assert (
        rows[0]["frames"]
        == json.loads((out / a / "product-monitor/frames.json").read_text())[2:6]
    )
(out / "monitor.json").write_text(json.dumps(rows, indent=2))
print("PASS Monitor common dry-state prefix, 25 50 51 29")
