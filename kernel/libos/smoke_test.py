# SPDX-License-Identifier: MPL-2.0

"""Run the LibOS boot and link checks in the Asterinas development container."""

import argparse
from functools import partial
import http.client
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import tempfile
import time


LIBOS = Path(__file__).resolve().parent
REPO = LIBOS.parents[1]
UDP_ADDRESS = ("127.0.0.1", 18080)
UDP_PAYLOAD = b"asterinas-libos-udp-echo\x00\xff"
HTTP_ADDRESS = ("127.0.0.1", 18081)
HTTP_MEMORY_BODY = b"Asterinas LibOS memory response\n"
HTTP_FILE_BODY = b"Asterinas LibOS archive response\n" * 4096
TCP_SYMBOLS = (
    "aster_bigtcp::iface::wire::tcp::",
    "aster_bigtcp::iface::poll_iface::pending::PendingTcpConn",
    "aster_bigtcp::socket::bound::tcp_conn::",
    "smoltcp::socket::tcp::",
)


def wait_for_ready(process, log_path, deadline, marker):
    while marker not in log_path.read_bytes():
        if process.poll() is not None:
            raise RuntimeError(f"guest exited before reporting {marker!r}")
        if time.monotonic() >= deadline:
            raise TimeoutError(f"guest did not report {marker!r}")
        time.sleep(0.1)


def wait_for_udp(process, log_path, deadline):
    wait_for_ready(process, log_path, deadline, b"LibOS UDP echo ready")
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
        client.connect(UDP_ADDRESS)
        client.settimeout(0.25)
        for _ in range(12):
            if time.monotonic() >= deadline:
                break
            client.send(UDP_PAYLOAD)
            try:
                reply = client.recv(2048)
            except TimeoutError:
                continue
            if reply != UDP_PAYLOAD:
                raise RuntimeError(f"unexpected UDP echo {reply!r}")
            return
    raise TimeoutError("guest did not echo the UDP payload")


def check_http(process, log_path, deadline, *, index_body):
    wait_for_ready(process, log_path, deadline, b"LibOS HTTP ready")
    for path, status, body in [("/index.html", 200, index_body), ("/missing", 404, b"Not Found\n")]:
        with socket.create_connection(HTTP_ADDRESS, timeout=5) as client:
            client.sendall(f"GET {path} HTTP/1.1\r\nHost: localhost\r\n".encode())
            time.sleep(0.05)
            client.sendall(b"\r\n")
            with http.client.HTTPResponse(client) as response:
                response.begin()
                if response.status != status or response.read() != body:
                    raise RuntimeError(f"unexpected HTTP response for {path} (status {response.status})")


def run_guest(command, directory, marker, timeout, *, probe=None):
    with tempfile.TemporaryDirectory(prefix="asterinas-libos-") as temporary:
        log_path = Path(temporary) / "guest.log"
        with log_path.open("wb") as log:
            process = subprocess.Popen(
                command,
                cwd=directory,
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
        deadline = time.monotonic() + timeout
        try:
            if probe is not None:
                probe(process, log_path, deadline)
            status = process.wait(timeout=max(0, deadline - time.monotonic()))
            if status != 0 or marker not in log_path.read_bytes():
                raise RuntimeError(f"missing {marker!r} or unsuccessful exit ({status})")
        except (RuntimeError, OSError, http.client.HTTPException, subprocess.TimeoutExpired) as error:
            output = log_path.read_text(errors="replace").splitlines()
            tail = "\n".join(output[-40:])
            raise RuntimeError(f"{' '.join(command)}: {error}\n{tail}") from error
        finally:
            # OSDK launches QEMU as a child, so terminate the process group on timeout.
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()


def inspect_elf(target_dir, app, required, excluded):
    name = f"aster-libos-{app}"
    elf = target_dir / "osdk" / name / f"{name}-osdk-bin"
    symbols = subprocess.check_output(["nm", "-C", "--defined-only", elf], text=True)
    missing = [prefix for prefix in required if prefix not in symbols]
    present = [prefix for prefix in excluded if prefix in symbols]
    if missing or present:
        raise RuntimeError(f"{name}: missing symbols {missing}, unexpected symbols {present}")
    return elf.stat().st_size


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--libos-only", action="store_true", help="skip the Linux ABI boot")
    parser.add_argument("--timeout", type=int, default=1200, help="seconds per build and boot")
    args = parser.parse_args()
    if args.timeout <= 0:
        parser.error("--timeout must be positive")

    metadata = subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"],
        cwd=REPO,
        text=True,
    )
    target_dir = Path(json.loads(metadata)["target_directory"])

    run_guest(
        ["cargo", "osdk", "run"],
        LIBOS / "apps" / "hello",
        b"Hello from Asterinas LibOS!",
        args.timeout,
    )
    inspect_elf(
        target_dir, "hello", ["aster_uart::"], ["aster_core::", "aster_network::", "aster_virtio::"]
    )
    print("Console boot and link checks passed", flush=True)

    required = ("aster_virtio::device::network::", "aster_bigtcp::")
    excluded = ("aster_core::", "aster_virtio::device::block::", "aster_virtio::device::filesystem::")
    for tcp in (False, True):
        features = ["--features", "tcp"] if tcp else []
        run_guest(
            ["cargo", "osdk", "run", *features],
            LIBOS / "apps" / "udp-echo",
            b"LibOS UDP echo finished",
            args.timeout,
            probe=wait_for_udp,
        )
        size = inspect_elf(
            target_dir,
            "udp-echo",
            required + (TCP_SYMBOLS if tcp else ()),
            excluded + (() if tcp else TCP_SYMBOLS),
        )
        profile = "TCP enabled" if tcp else "UDP-only"
        print(f"UDP echo and link checks passed ({profile}, {size} ELF bytes)", flush=True)

    file_symbols = ("aster_libos::files::BootFiles", "cpio_decoder::")
    with tempfile.TemporaryDirectory(prefix="asterinas-libos-http-") as temporary:
        fixture = Path(temporary)
        (fixture / "index.html").write_bytes(HTTP_FILE_BODY)
        archive = fixture / "files.cpio"
        with archive.open("wb") as output:
            subprocess.run(
                ["cpio", "-o", "-H", "newc"], cwd=fixture,
                input=b"index.html\n", stdout=output, check=True,
            )

        for files in (False, True):
            features = ["--features", "files", "--initramfs", str(archive)] if files else []
            run_guest(
                ["cargo", "osdk", "run", *features],
                LIBOS / "apps" / "http",
                b"LibOS HTTP finished",
                args.timeout,
                probe=partial(check_http, index_body=HTTP_FILE_BODY if files else HTTP_MEMORY_BODY),
            )
            size = inspect_elf(
                target_dir, "http",
                required + TCP_SYMBOLS + (file_symbols if files else ()),
                excluded + (() if files else file_symbols),
            )
            profile = "archive" if files else "memory"
            print(f"HTTP response and link checks passed ({profile}, {size} ELF bytes)", flush=True)

    if not args.libos_only:
        run_guest(
            ["make", "run_kernel", "AUTO_TEST=boot", "CONSOLE=ttyS0", "QEMU_DISPLAY=none"],
            REPO,
            b"Successfully booted.",
            args.timeout,
        )
        print("Linux ABI boot check passed", flush=True)


if __name__ == "__main__":
    main()
