#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Prepare and run the conventional Linux guest used by G1."""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import uuid


SERVICE = """[Unit]
Description=G1 action arbiter
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=nobody
NoNewPrivileges=yes
ExecStart=/usr/local/bin/action-arbiter arbiter 0.0.0.0:8000 0.0.0.0:8001
StandardOutput=journal+console
StandardError=inherit

[Install]
WantedBy=multi-user.target
"""


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def prepare(args):
    image, binary = args.image.resolve(strict=True), args.arbiter.resolve(strict=True)
    info = json.loads(subprocess.check_output(["qemu-img", "info", "--output=json", image], text=True))
    if info["format"] != "qcow2" or "backing-filename" in info:
        raise ValueError("G1 base image must be a standalone qcow2")
    elf = subprocess.check_output(["readelf", "-h", "-l", "-d", binary], text=True)
    if "X86-64" not in elf or "INTERP" in elf or "(NEEDED)" in elf:
        raise ValueError("G1 requires a static x86_64 Linux arbiter binary")

    out = args.work_dir.resolve()
    out.mkdir(parents=True, exist_ok=False)
    document = {
        "users": [],
        "disable_root": True,
        "ssh_pwauth": False,
        "write_files": [
            {
                "path": "/usr/local/bin/action-arbiter",
                "permissions": "0755",
                "encoding": "b64",
                "content": base64.b64encode(binary.read_bytes()).decode("ascii"),
            },
            {
                "path": "/etc/systemd/system/action-arbiter.service",
                "permissions": "0644",
                "content": SERVICE,
            },
        ],
        "runcmd": [["systemctl", "daemon-reload"],
                   ["systemctl", "enable", "--now", "action-arbiter.service"]],
    }
    (out / "user-data").write_text("#cloud-config\n" + json.dumps(document), encoding="utf-8")
    (out / "meta-data").write_text(
        f"instance-id: arbiter-g1-{uuid.uuid4().hex}\nlocal-hostname: arbiter-g1\n",
        encoding="ascii",
    )
    subprocess.run(["cloud-localds", out / "seed.img", out / "user-data", out / "meta-data"], check=True)
    subprocess.run(
        ["qemu-img", "create", "-f", "qcow2", "-F", "qcow2", "-b", image, out / "root.qcow2"],
        check=True,
    )
    (out / "inputs.json").write_text(
        json.dumps({"base_image": str(image), "base_sha256": sha256(image),
                    "arbiter_sha256": sha256(binary)}, indent=2) + "\n", encoding="utf-8",
    )


def qemu_command(args):
    out = args.work_dir.resolve()
    firmware = args.ovmf.resolve(strict=True)
    root = (out / "root.qcow2").resolve(strict=True)
    seed = (out / "seed.img").resolve(strict=True)
    # QEMU doubles commas within option values such as disk paths.
    disk = lambda path: str(path).replace(",", ",,")
    net = (
        f"user,id=net0,hostfwd=udp:127.0.0.1:{args.cycle_port}-:8000,"
        f"hostfwd=udp:127.0.0.1:{args.proposal_port}-:8001"
    )
    return [
        "qemu-system-x86_64", "-accel", args.accel, "-machine", "q35", "-bios", str(firmware),
        "-cpu", "max", "-m", "512M", "-smp", "1", "-display", "none", "-monitor", "none",
        "-serial", "stdio", "-no-reboot", "-netdev", net,
        "-device", "virtio-net-pci,netdev=net0,disable-legacy=on",
        "-drive", f"file={disk(root)},if=virtio,format=qcow2",
        "-drive", f"file={disk(seed)},if=virtio,format=raw,readonly=on",
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    build = commands.add_parser("prepare")
    build.add_argument("--image", type=Path, required=True)
    build.add_argument("--arbiter", type=Path, required=True)
    build.add_argument("--work-dir", type=Path, required=True)
    boot = commands.add_parser("run")
    boot.add_argument("--work-dir", type=Path, required=True)
    boot.add_argument("--ovmf", type=Path, required=True)
    boot.add_argument("--accel", choices=("kvm", "tcg"), default="kvm")
    boot.add_argument("--cycle-port", type=int, default=18090)
    boot.add_argument("--proposal-port", type=int, default=18091)
    args = parser.parse_args()
    if args.command == "prepare":
        prepare(args)
        return
    if args.accel == "kvm" and not os.access("/dev/kvm", os.R_OK | os.W_OK):
        parser.error("the QEMU process needs read/write access to /dev/kvm")
    if not all(1 <= port <= 65535 for port in (args.cycle_port, args.proposal_port)):
        parser.error("UDP ports must be between 1 and 65535")
    if args.cycle_port == args.proposal_port:
        parser.error("the cycle and proposal ports must differ")
    command = qemu_command(args)
    print(json.dumps(command), flush=True)
    os.execvp(command[0], command)


if __name__ == "__main__":
    main()
