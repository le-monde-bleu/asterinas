# SPDX-License-Identifier: MPL-2.0

"""Run the LibOS boot and link checks in the Asterinas development container."""

import argparse
from functools import partial
import hashlib
import http.client
from itertools import product
import json
import os
from pathlib import Path
import re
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
BACKGROUND_SYMBOLS = ("aster_libos::net::background::",)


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


def check_http_timeout(process, log_path, deadline):
    wait_for_ready(process, log_path, deadline, b"LibOS HTTP ready")
    # A complete request queued behind an incomplete one must still be served.
    with socket.create_connection(HTTP_ADDRESS, timeout=12) as slow:
        slow.sendall(b"GET /index.html HTTP/1.1\r\n")
        started = time.monotonic()
        time.sleep(0.1)
        with socket.create_connection(HTTP_ADDRESS, timeout=12) as queued:
            queued.sendall(b"GET /index.html HTTP/1.1\r\nHost: localhost\r\n\r\n")
            if slow.recv(1) or time.monotonic() - started < 4:
                raise RuntimeError("incomplete HTTP request was not closed by its deadline")
            with http.client.HTTPResponse(queued) as response:
                response.begin()
                if response.status != 200 or response.read() != HTTP_MEMORY_BODY:
                    raise RuntimeError("HTTP request queued behind a timeout did not finish")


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
            output = log_path.read_bytes()
            if status != 0 or marker not in output:
                raise RuntimeError(f"missing {marker!r} or unsuccessful exit ({status})")
            return output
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


def cargo_features(*names):
    selected = [name for name in names if name]
    return ["--features", ",".join(selected)] if selected else []


def command_output(*command, directory=REPO, env=None):
    return subprocess.check_output(command, cwd=directory, env=env, text=True).strip()


def dependency_inventory(tree, registered_components):
    packages = set()
    component_paths = {}
    parents = []
    for line in tree.splitlines():
        depth, description = line.split("|", 1)
        depth = int(depth)
        description = description.removesuffix(" (*)").replace(f"{REPO}/", "")
        packages.add(description)
        name = description.split(maxsplit=1)[0]
        parents[depth:] = [name]
        if name in registered_components:
            component_paths.setdefault(name, parents.copy())
    return sorted(packages), component_paths


def component_initializations(guest_log):
    stages = {}
    for line in guest_log.decode(errors="replace").splitlines():
        event = re.search(r"LibOS component (\w+) ([\w-]+) (ok|error)$", line)
        if event:
            stage, component, outcome = event.groups()
            stages.setdefault(stage, {})[component] = outcome
        completed = re.search(r"LibOS component stage (\w+) complete$", line)
        if completed:
            stages.setdefault(completed[1], {})
    return stages


def record_image(target_dir, package, guest_log=b""):
    # Only report mode needs Python 3.11's TOML reader.
    import tomllib

    bundle_dir = target_dir / "osdk" / package
    with (bundle_dir / "bundle.toml").open("rb") as source:
        bundle = tomllib.load(source)
    config = bundle["config"]
    build = config["build"]
    boot = config["run"]["boot"]
    target = f"{config['target_arch']}-unknown-none"
    # OSDK builds in a generated workspace with its own resolved dependencies.
    build_dir = bundle_dir.with_name(f"{package}-run-base")
    tree_command = [
        "cargo", "tree", "--locked", "--target", target, "--prefix", "depth", "--format", "|{p}",
        "-e", "normal,no-proc-macro",
    ]
    if build["features"]:
        tree_command.extend(["--features", ",".join(build["features"])])
    if build["no_default_features"]:
        tree_command.append("--no-default-features")
    for override in build["override_configs"]:
        tree_command.extend(["--config", override])
    tree_env = dict(os.environ, RUSTFLAGS=bundle["kernel_rustflags"])
    tree_env.pop("RUSTUP_TOOLCHAIN", None)
    with (REPO / "Components.toml").open("rb") as source:
        registered_components = {item["name"] for item in tomllib.load(source)["components"].values()}
    packages, component_paths = dependency_inventory(
        command_output(*tree_command, directory=build_dir, env=tree_env), registered_components
    )
    initializations = component_initializations(guest_log)
    if guest_log and package.startswith("aster-libos-"):
        if set(initializations) != {"Bootstrap", "Kthread"}:
            raise RuntimeError(f"{package}: missing component initialization trace")
        if not any(callbacks.get("aster-uart") == "ok" for callbacks in initializations.values()):
            raise RuntimeError(f"{package}: UART initialization was not observed")
        if "aster-virtio" in component_paths and not any(
            callbacks.get("aster-virtio") == "ok" for callbacks in initializations.values()
        ):
            raise RuntimeError(f"{package}: VirtIO initialization was not observed")
    with (build_dir / "Cargo.lock").open("rb") as lockfile:
        lock_digest = hashlib.file_digest(lockfile, "sha256").hexdigest()

    elf = bundle_dir / bundle["aster_bin"]["path"]
    iso = bundle_dir / bundle["vm_image"]["path"]
    sections = {}
    for line in command_output("size", "-A", "-d", str(elf)).splitlines():
        fields = line.split()
        if len(fields) == 3 and fields[1].isdecimal() and fields[2].isdecimal():
            sections[fields[0]] = int(fields[1])

    initramfs = None
    if archive := bundle.get("initramfs"):
        with (bundle_dir / archive["path"]).open("rb") as image:
            initramfs = {
                "bytes": archive["size"],
                "sha256": hashlib.file_digest(image, "sha256").hexdigest(),
            }

    return {
        "package": package,
        "target": target,
        "build": build,
        "kernel_rustflags": bundle["kernel_rustflags"],
        "boot_method": boot["method"],
        "kernel_arguments": boot["kcmdline"],
        "grub": config["run"]["grub"],
        "qemu": config["run"]["qemu"],
        "elf_bytes": elf.stat().st_size,
        "elf_section_bytes": sections,
        "iso_bytes": iso.stat().st_size,
        "initramfs": initramfs,
        "target_packages": packages,
        "selected_component_paths": component_paths,
        "observed_component_initializations": initializations,
        "build_lockfile_sha256": lock_digest,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--libos-only", action="store_true", help="skip the Linux ABI boot")
    parser.add_argument(
        "--compare-network-polling", action="store_true",
        help="run the same network probes with manual and background polling",
    )
    parser.add_argument("--timeout", type=int, default=1200, help="seconds per build and boot")
    parser.add_argument("--report", type=Path, help="write measurements as JSON after the checks")
    parser.add_argument("--source-commit", help="commit of an exported source tree without Git metadata")
    args = parser.parse_args()
    if args.timeout <= 0:
        parser.error("--timeout must be positive")
    if args.source_commit and args.report is None:
        parser.error("--source-commit requires --report")

    metadata = subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"],
        cwd=REPO,
        text=True,
    )
    target_dir = Path(json.loads(metadata)["target_directory"])
    images = {}
    trace = ["--kcmd-args=libos.component_trace"] if args.report is not None else []

    guest_log = run_guest(
        ["cargo", "osdk", "run", *trace],
        LIBOS / "apps" / "hello",
        b"Hello from Asterinas LibOS!",
        args.timeout,
    )
    inspect_elf(
        target_dir, "hello", ["aster_uart::"], ["aster_core::", "aster_network::", "aster_virtio::"]
    )
    print("Console boot and link checks passed", flush=True)
    if args.report is not None:
        images["console"] = record_image(target_dir, "aster-libos-hello", guest_log)

    required = ("aster_virtio::device::network::", "aster_bigtcp::")
    excluded = ("aster_core::", "aster_virtio::device::block::", "aster_virtio::device::filesystem::")
    modes = (False, True) if args.compare_network_polling else (False,)
    for background, tcp in product(modes, (False, True)):
        features = cargo_features("tcp" if tcp else None, "background-net" if background else None)
        guest_log = run_guest(
            ["cargo", "osdk", "run", *features, *trace],
            LIBOS / "apps" / "udp-echo",
            b"LibOS UDP echo finished",
            args.timeout,
            probe=wait_for_udp,
        )
        size = inspect_elf(
            target_dir,
            "udp-echo",
            required + (TCP_SYMBOLS if tcp else ()) + (BACKGROUND_SYMBOLS if background else ()),
            excluded + (() if tcp else TCP_SYMBOLS) + (() if background else BACKGROUND_SYMBOLS),
        )
        profile = "TCP enabled" if tcp else "UDP-only"
        suffix = "-background" if background else ""
        profile += ", background polling" if background else ", manual polling"
        print(f"UDP echo and link checks passed ({profile}, {size} ELF bytes)", flush=True)
        if args.report is not None:
            images[("udp-tcp-enabled" if tcp else "udp-only") + suffix] = record_image(
                target_dir, "aster-libos-udp-echo", guest_log
            )

    file_symbols = ("aster_libos::files::BootFiles", "cpio_decoder::")
    file_body = HTTP_MEMORY_BODY if args.report is not None else HTTP_FILE_BODY
    with tempfile.TemporaryDirectory(prefix="asterinas-libos-http-") as temporary:
        fixture = Path(temporary)
        index = fixture / "index.html"
        index.write_bytes(file_body)
        index.chmod(0o644)
        os.utime(index, (0, 0))
        # GNU cpio stores the inode's data under the last of its linked names.
        (fixture / "linked-index.html").hardlink_to(index)
        archive = fixture / "files.cpio"
        with archive.open("wb") as output:
            subprocess.run(
                ["cpio", "-o", "-H", "newc", "--reproducible", "--owner=0:0"], cwd=fixture,
                input=b"index.html\nlinked-index.html\n", stdout=output, check=True,
            )

        for background, files in product(modes, (False, True)):
            features = cargo_features("files" if files else None, "background-net" if background else None)
            if files:
                features.extend(["--initramfs", str(archive)])
            guest_log = run_guest(
                ["cargo", "osdk", "run", *features, *trace],
                LIBOS / "apps" / "http",
                b"LibOS HTTP finished",
                args.timeout,
                probe=partial(check_http, index_body=file_body if files else HTTP_MEMORY_BODY),
            )
            size = inspect_elf(
                target_dir, "http",
                required + TCP_SYMBOLS + (file_symbols if files else ())
                + (BACKGROUND_SYMBOLS if background else ()),
                excluded + (() if files else file_symbols) + (() if background else BACKGROUND_SYMBOLS),
            )
            profile = "archive" if files else "memory"
            mode = "background" if background else "manual"
            print(f"HTTP response and link checks passed ({profile}, {mode}, {size} ELF bytes)", flush=True)
            if args.report is not None:
                suffix = "-background" if background else ""
                images[f"http-{profile}{suffix}"] = record_image(target_dir, "aster-libos-http", guest_log)

    if args.compare_network_polling:
        for background in modes:
            features = cargo_features("background-net" if background else None)
            run_guest(
                ["cargo", "osdk", "run", *features, *trace],
                LIBOS / "apps" / "http",
                b"LibOS HTTP finished",
                args.timeout,
                probe=check_http_timeout,
            )
            mode = "background" if background else "manual"
            print(f"HTTP timeout and queued request checks passed ({mode})", flush=True)

    if not args.libos_only:
        guest_log = run_guest(
            ["make", "run_kernel", "AUTO_TEST=boot", "CONSOLE=ttyS0", "QEMU_DISPLAY=none"],
            REPO,
            b"Successfully booted.",
            args.timeout,
        )
        print("Linux ABI boot check passed", flush=True)
        if args.report is not None:
            images["linux-abi"] = record_image(target_dir, "asterinas", guest_log)

    if args.report is not None:
        commit = args.source_commit or command_output("git", "rev-parse", "HEAD")
        dirty = None if args.source_commit else bool(command_output("git", "status", "--porcelain"))
        report = {
            "source_commit": commit,
            "source_dirty": dirty,
            "rustc": command_output("rustc", "--version", "--verbose"),
            "osdk": command_output("cargo", "osdk", "--version"),
            "qemu": command_output("qemu-system-x86_64", "--version"),
            "http_body_bytes": len(HTTP_MEMORY_BODY),
            "http_body_sha256": hashlib.sha256(HTTP_MEMORY_BODY).hexdigest(),
            "images": images,
        }
        args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
