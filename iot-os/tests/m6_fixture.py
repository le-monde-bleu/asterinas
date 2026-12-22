# SPDX-License-Identifier: MPL-2.0
from pathlib import Path
import shutil, json, hashlib
from m3_fixture import thread_service

root = Path(__file__).resolve().parents[1]
cases = (
    "temp-event temp-workers udp-event udp-workers temp-batch udp-batch "
    "svc-dense-basic svc-dense-scaled svc-sparse-basic svc-sparse-scaled "
    "temp-event-pages temp-workers-pages temp-event-slabs temp-workers-slabs "
    "temp-joint udp-joint temp-old udp-old svc-old"
).split()


def fixture(path, name, arch):
    role, mode, *params = name.split("-")
    if role == "svc":
        thread_service(path, False)
        file = path / "app/src/lib.rs"
        text = file.read_text().replace(
            "for value in [5, 7]",
            "assert!(ctx.service(13).is_err());\n        assert!(ctx.service(65536).is_err());\n        for value in [5, 7]",
        )
        if mode != "old":
            file.write_text(text)
    else:
        src = (
            root
            / "applications"
            / ("temperature" if role == "temp" else "industrial-gateway")
        )
        shutil.copytree(src, path, ignore=shutil.ignore_patterns("target"))
        # Only the external project copy needs to accept local overrides.
        path.chmod(0o755)
        (path / "system.toml").chmod(0o644)
    text = (path / "product.toml").read_text().replace('"riscv64"', f'"{arch}"')
    if mode != "old":
        text += "\n[modules]\n"
        if role == "svc":
            text += f'dispatcher = "flow.{mode}"\nservices = "flow.{params[0]}"\n'
            if params[0] == "scaled":
                text += "operation = 95\n"
        else:
            if mode == "batch":
                (path / "flow").mkdir()
                shutil.copyfile(root / "developer/m6/batch.rs", path / "flow/batch.rs")
                runner = "client.batch"
            else:
                runner = "flow." + ("workers" if mode == "joint" else mode)
            text += f'executor = "{runner}"\n'
            if params:
                text += f'global_heap = "mem.{params[0]}"\n'
            if mode == "joint":
                text += 'dispatcher="flow.sparse"\nservices="flow.scaled"\nglobal_heap="mem.slabs"\nscheduler="rt.fifo"\nready_queue="rt.ring"\ntask_record="rt.split"\ncontroller="rt.tiered"\n'
    cfg = path / "system.toml"
    cfg.write_text(text)
    vectors = json.loads((path / "vectors.json").read_text())
    if role == "svc" and params == ["scaled"]:
        vectors["expected"] = [12, 16]
    return cfg, vectors


def snapshot():
    roots = ["src", "runtime", "tools", "contracts", "components", "crates", "applications", "developer/m6"]
    return {
        str(p.relative_to(root)): hashlib.sha256(p.read_bytes()).hexdigest()
        for top in roots
        for p in (root / top).rglob("*")
        if p.is_file() and not {"target", "__pycache__"}.intersection(p.parts)
    }


def peers(port, d):
    """Same sequence, different client sockets. A swapped or extra reply fails."""
    import socket, struct, select

    samples = []
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as a, socket.socket(
        socket.AF_INET, socket.SOCK_DGRAM
    ) as b:
        for s in (a, b):
            s.connect(("127.0.0.1", port))
            s.settimeout(8)
        for seq in (300, 301):
            requests = [
                struct.pack("!2sBBII", b"GW", i, 1, seq, v)
                for i, v in enumerate((9, 96))
            ]
            for s, r in zip((a, b), requests):
                s.send(r)
            for i, (s, r) in enumerate(zip((a, b), requests)):
                packet = s.recv(128)
                assert (
                    len(packet) == 16
                    and packet[:8] == r[:8]
                    and packet[8] == i
                    and packet[12:] == r[8:]
                )
                samples.append([s.getsockname()[1], r.hex(), packet.hex()])
        assert not select.select([a, b], [], [], 0.12)[0]
    (d / "peers.json").write_text(json.dumps(samples, indent=2))
