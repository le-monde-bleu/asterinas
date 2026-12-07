# SPDX-License-Identifier: MPL-2.0

"""Boot one picoserve image with two different VirtIO filesystem exports."""

import argparse
from contextlib import contextmanager
import hashlib
import http.client
import json
import os
from pathlib import Path
import socket
import subprocess
import time


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


@contextmanager
def process(args, logfile):
    with logfile.open("xb") as log, subprocess.Popen(
        args, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT
    ) as child:
        try:
            yield child
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()


def wait_for(child, ready, logfile):
    deadline = time.monotonic() + 50
    while not ready():
        if child.poll() is not None or time.monotonic() >= deadline:
            raise RuntimeError(f"Process did not become ready. See {logfile}")
        time.sleep(0.05)


def request(port, path, expected_status, expected_body=None):
    client = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    try:
        client.request("GET", path)
        response = client.getresponse()
        if response.status != expected_status:
            raise RuntimeError(f"{path}: unexpected HTTP {response.status}")
        limit = len(expected_body) if expected_body is not None else 4096
        body = response.read(limit + 1)
        if len(body) > limit:
            raise RuntimeError(f"{path}: unexpected body of {len(body)} bytes")
        body_sha256 = hashlib.sha256(body).hexdigest()
        if expected_body is not None and body != expected_body:
            expected_sha256 = hashlib.sha256(expected_body).hexdigest()
            raise RuntimeError(f"{path}: expected {expected_sha256}, got {body_sha256}")
        return {"status": response.status, "bytes": len(body), "sha256": body_sha256}
    finally:
        client.close()


def boot(image, work, daemon, firmware, expected, *, readonly_export):
    export = work / "shared"
    export.mkdir(parents=True)
    payload = export / "32768bytes.html"
    payload.write_bytes(expected)
    (export / "short.html").touch()
    channel = work / "vfs.sock"
    host_sha256 = digest(payload)
    image_sha256 = digest(image)
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    daemon_args = [daemon, "--shared-dir", str(export), "--socket-path", str(channel), "--cache", "never"]
    if readonly_export:
        daemon_args.append("--readonly")
    socket_path = str(channel).replace(",", ",,")
    qemu_args = [
        "qemu-system-x86_64", "-machine", "q35,accel=kvm,memory-backend=mem",
        "-object", "memory-backend-memfd,id=mem,size=1G,share=on", "-cpu", "host",
        "-bios", firmware, "-m", "1G", "-smp", "1", "-display", "none",
        "-monitor", "none", "-serial", "stdio", "-no-reboot", "-boot", "d", "-cdrom", str(image),
        "-netdev", f"user,id=n,hostfwd=tcp:127.0.0.1:{port}-:8000",
        "-device", "virtio-net-pci,netdev=n,disable-legacy=on",
        "-chardev", f"socket,id=fs,path={socket_path}",
        "-device", "vhost-user-fs-pci,chardev=fs,tag=aster-virtiofs",
    ]
    daemon_log = work / "virtiofsd.log"
    serial = work / "serial.log"
    with process(daemon_args, daemon_log) as server:
        wait_for(server, channel.is_socket, daemon_log)
        with process(qemu_args, serial) as guest:
            wait_for(guest, lambda: b"LibOS picoserve ready" in serial.read_bytes(), serial)
            responses = {
                "file": request(port, "/32768bytes.html", 200, expected),
                "empty_file": request(port, "/short.html", 200, b""),
                "missing_file": request(port, "/missing.html", 404),
            }
    if digest(image) != image_sha256 or digest(payload) != host_sha256:
        raise RuntimeError("The run changed its boot image or input file")
    return {
        "image_sha256": image_sha256, "host_sha256": host_sha256,
        "qemu": qemu_args, "virtiofsd": daemon_args, "host_export_readonly": readonly_export,
        "responses": responses,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("output", type=Path, help="New directory for both exports and logs")
    parser.add_argument("--daemon", default="/usr/libexec/virtiofsd")
    parser.add_argument("--ovmf", default=os.environ.get("OVMF_PATH", "/root/ovmf/release/OVMF.fd"))
    args = parser.parse_args()
    image = args.image.resolve(strict=True)
    args.output.mkdir()
    output = args.output.resolve()
    help_text = subprocess.check_output([args.daemon, "--help"], timeout=10)
    readonly_export = b"--readonly" in help_text
    first = boot(image, output / "first", args.daemon, args.ovmf, b"A" * 32768,
                 readonly_export=readonly_export)
    second = boot(image, output / "second", args.daemon, args.ovmf, b"B" * 32768,
                  readonly_export=readonly_export)
    if first["image_sha256"] != second["image_sha256"]:
        raise RuntimeError("The boots used different images")
    (output / "summary.json").write_text(json.dumps({"first": first, "second": second}, indent=2) + "\n")
    print("picoserve returned both host files and the boot image hash matched")


if __name__ == "__main__":
    main()
