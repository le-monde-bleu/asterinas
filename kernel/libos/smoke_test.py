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
UDP_SECOND_ADDRESS = ("127.0.0.1", 18087)
UDP_PAYLOAD = b"asterinas-libos-udp-echo\x00\xff"
HTTP_ADDRESS = ("127.0.0.1", 18081)
PICOSERVE_ADDRESS = ("127.0.0.1", 18082)
HTTP_MEMORY_BODY = b"Asterinas LibOS memory response\n"
HTTP_FILE_BODY = b"Asterinas LibOS archive response\n" * 4096
HTTP_ABOUT_BODY = b"Asterinas LibOS static files\n"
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


def check_udp_multi_socket(process, log_path, deadline):
    wait_for_ready(process, log_path, deadline, b"LibOS UDP multi-socket ready after timeout")
    with (
        socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as first,
        socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as second,
    ):
        for client, addr in ((first, UDP_ADDRESS), (second, UDP_SECOND_ADDRESS)):
            client.connect(addr)
            client.settimeout(0.25)
        for _ in range(12):
            if time.monotonic() >= deadline:
                raise TimeoutError("guest did not reply on the second socket")
            second.send(b"second alone")
            try:
                if second.recv(2048) != b"second alone":
                    raise RuntimeError("unexpected echo on the second socket")
                break
            except TimeoutError:
                continue
        else:
            raise TimeoutError("guest did not reply on the second socket")

        first.send(b"first pair")
        second.send(b"second pair")
        if first.recv(2048) != b"first pair":
            raise RuntimeError("unexpected echo on the first socket")
        # An earlier retry can leave a duplicate of the first request queued.
        second.settimeout(1)
        while True:
            reply = second.recv(2048)
            if reply == b"second pair":
                break
            if reply != b"second alone" or time.monotonic() >= deadline:
                raise RuntimeError("unexpected echo on the second socket")


def check_http_timeout(process, log_path, deadline):
    wait_for_ready(process, log_path, deadline, b"LibOS HTTP ready")
    # Resolve the guest's next hop before opening connections whose order matters.
    request_http("/index.html", 200, HTTP_MEMORY_BODY, deadline)
    # A complete request queued behind an incomplete one must still be served.
    with socket.create_connection(HTTP_ADDRESS, timeout=12) as slow:
        slow.sendall(b"GET /index.html HTTP/1.1\r\n")
        started = time.monotonic()
        time.sleep(0.25)
        with socket.create_connection(HTTP_ADDRESS, timeout=12) as queued:
            queued.sendall(b"GET /index.html HTTP/1.1\r\nHost: localhost\r\n\r\n")
            time.sleep(0.25)
            with socket.create_connection(HTTP_ADDRESS, timeout=12) as newer:
                newer.sendall(b"GET /index.html HTTP/1.1\r\n")
                if slow.recv(1) or time.monotonic() - started < 4:
                    raise RuntimeError("incomplete HTTP request was not closed by its deadline")
                # This must finish before the newer incomplete request gets its own timeout.
                queued.settimeout(4)
                with http.client.HTTPResponse(queued) as response:
                    response.begin()
                    if response.status != 200 or response.read() != HTTP_MEMORY_BODY:
                        raise RuntimeError("HTTP request queued behind a timeout did not finish")


def request_http(path, status, body, deadline, *, fragment_delay=0, address=HTTP_ADDRESS,
                 source_address=None):
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        raise TimeoutError("HTTP requests exceeded the smoke deadline")
    with socket.create_connection(address, timeout=min(8, remaining),
                                  source_address=source_address) as client:
        client.sendall(f"GET {path} HTTP/1.1\r\nHost: localhost\r\n".encode())
        if fragment_delay:
            time.sleep(fragment_delay)
        started = time.perf_counter_ns()
        client.sendall(b"\r\n")
        with http.client.HTTPResponse(client) as response:
            response.begin()
            contents = response.read()
            if response.status != status or (body is not None and contents != body):
                raise RuntimeError(f"unexpected HTTP response for {path} (status {response.status})")
    if time.monotonic() >= deadline:
        raise TimeoutError("HTTP requests exceeded the smoke deadline")
    return time.perf_counter_ns() - started


def check_http(process, log_path, deadline, *, index_body, sustained=False, archive=False):
    wait_for_ready(process, log_path, deadline, b"LibOS HTTP ready")
    cases = (
        ("/index.html", 200, index_body),
        ("/assets/about.txt", 200, HTTP_ABOUT_BODY),
        ("/empty.txt", 200, b""),
        ("/missing", 404, b"Not Found\n"),
        ("/../index.html", 404, b"Not Found\n"),
    )
    for case in cases:
        request_http(*case, deadline, fragment_delay=0.05)
    if archive:
        request_http("/linked-index.html", 200, index_body, deadline)
    if sustained:
        # Exercise the listener after its three-second accept deadline passes.
        time.sleep(4)
        measurements = []
        for _ in range(8):
            for case in cases:
                started = time.monotonic()
                request_http(*case, deadline)
                measurements.append((time.monotonic() - started) * 1000)
        measurements.sort()
        return {
            "verified_requests": len(measurements),
            "mean_ms": sum(measurements) / len(measurements),
            "p95_ms": measurements[(95 * len(measurements) + 99) // 100 - 1],
        }
    return None


def check_picoserve(process, log_path, deadline, *, address=PICOSERVE_ADDRESS):
    wait_for_ready(process, log_path, deadline, b"LibOS picoserve ready")
    request = partial(request_http, address=address)
    request("/index.html", 200, HTTP_MEMORY_BODY, deadline)

    # Send more unread data than the TCP receive window can hold. The server
    # must reopen the window as it drains pending data during shutdown.
    with socket.create_connection(address, timeout=8) as client:
        first = b"GET /index.html HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        follow_up = b"GET /missing HTTP/1.1\r\nHost: localhost\r\n\r\n"
        client.sendall(first + follow_up * 4096)
        client.shutdown(socket.SHUT_WR)
        with http.client.HTTPResponse(client) as response:
            response.begin()
            if response.status != 200 or response.read() != HTTP_MEMORY_BODY:
                raise RuntimeError("picoserve did not finish its response before closing")
        if client.recv(1):
            raise RuntimeError("picoserve did not close after the first response")

    with socket.create_connection(address, timeout=12) as client:
        client.sendall(b"GET /index.html HTTP/1.1\r\n")
        started = time.monotonic()
        try:
            reply = client.recv(256)
        except ConnectionResetError:
            reply = b""
        if time.monotonic() - started < 2 or (reply and b" 408 " not in reply):
            raise RuntimeError("picoserve did not time out the incomplete request")
    request("/index.html", 200, HTTP_MEMORY_BODY, deadline)

    time.sleep(4)
    cases = (
        ("/", 200, HTTP_MEMORY_BODY),
        ("/assets/about.txt", 200, HTTP_ABOUT_BODY),
        ("/empty.txt", 200, b""),
        ("/missing", 404, None),
    )
    for _ in range(10):
        for case in cases:
            request(*case, deadline)


def qemu_cpu_thread(process):
    for stat_path in Path("/proc").glob("[0-9]*/stat"):
        try:
            label, fields = stat_path.read_text().rsplit(") ", 1)
            if int(fields.split()[2]) != process.pid or "(qemu-system" not in label:
                continue
            for comm in stat_path.parent.glob("task/*/comm"):
                if comm.read_text().startswith("CPU 0/"):
                    return comm.with_name("stat")
        except (FileNotFoundError, ProcessLookupError):
            continue
    raise RuntimeError("could not locate QEMU vCPU 0 in the guest process group")


def cpu_ticks(stat_path):
    fields = stat_path.read_text().rsplit(") ", 1)[1].split()
    return int(fields[11]) + int(fields[12])


def wait_measurement(process, log_path, deadline):
    wait_for_ready(process, log_path, deadline, b"LibOS picoserve ready")
    cpu_thread = qemu_cpu_thread(process)
    request = partial(request_http, address=PICOSERVE_ADDRESS)
    batch_size = 64
    results = []
    for batch, delay in enumerate((0, 0.01, 0.05), 1):
        before = cpu_ticks(cpu_thread)
        samples = [
            request("/", 200, HTTP_MEMORY_BODY, deadline, fragment_delay=delay)
            for _ in range(batch_size)
        ]
        connections = batch * batch_size
        wait_for_ready(process, log_path, deadline, f"LibOS wait metrics {connections} ".encode())
        results.append({
            "fragment_delay_ms": round(delay * 1000),
            "response_ns_after_last_fragment": samples,
            "vcpu_ticks": cpu_ticks(cpu_thread) - before,
        })
    return results


def run_guest(command, directory, marker, timeout, *, probe=None, expected_status=0, env=None):
    with tempfile.TemporaryDirectory(prefix="asterinas-libos-") as temporary:
        log_path = Path(temporary) / "guest.log"
        with log_path.open("wb") as log:
            process = subprocess.Popen(
                command,
                cwd=directory,
                env=env,
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
        deadline = time.monotonic() + timeout
        try:
            probe_result = None
            if probe is not None:
                probe_result = probe(process, log_path, deadline)
            if marker is None:
                if process.poll() is not None:
                    raise RuntimeError("persistent guest exited during probe")
                return log_path.read_bytes(), probe_result
            status = process.wait(timeout=max(0, deadline - time.monotonic()))
            output = log_path.read_bytes()
            if status != expected_status or marker not in output:
                raise RuntimeError(
                    f"expected marker {marker!r} and exit {expected_status}, got exit {status}"
                )
            return output, probe_result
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


def http_file_setup_ticks(guest_log):
    match = re.search(rb"LibOS HTTP file setup ticks (\d+)(?=[\r\n]|$)", guest_log)
    if match is None:
        raise RuntimeError("HTTP guest did not report file setup duration")
    return int(match[1])


def record_image(target_dir, package, guest_log=b""):
    # Only report mode needs Python 3.11's TOML reader.
    import tomllib

    bundle_dir = target_dir / "osdk" / package
    with (bundle_dir / "bundle.toml").open("rb") as source:
        bundle = tomllib.load(source)
    config = bundle["config"]
    build = config["run"]["build"]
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


def check_shared_bootarchive(timeout):
    with tempfile.TemporaryDirectory(prefix="asterinas-bootarchive-") as temporary:
        fixture = Path(temporary)
        (fixture / "index.html").write_bytes(HTTP_MEMORY_BODY)
        (fixture / "linked-index.html").hardlink_to(fixture / "index.html")
        (fixture / "assets").mkdir()
        (fixture / "assets/about.txt").write_bytes(HTTP_ABOUT_BODY)
        (fixture / "empty.txt").touch()
        (fixture / "symlink").symlink_to("index.html")
        subprocess.run(
            ["cc", "-static", "-O2", "-Wall", "-Wextra", "-Werror",
             LIBOS / "tests" / "bootarchive_init.c", "-o", fixture / "init"],
            check=True,
        )
        archive = fixture / "files.cpio"
        with archive.open("wb") as output:
            subprocess.run(
                ["cpio", "-o", "-H", "newc", "--reproducible", "--owner=0:0"],
                cwd=fixture, input=b"init\nindex.html\nlinked-index.html\nassets\nassets/about.txt\nempty.txt\nsymlink\n",
                stdout=output, check=True,
            )

        for policy in ("files", "scan-files", "tree-files"):
            run_guest(
                ["cargo", "osdk", "run", *cargo_features(policy), "--initramfs", str(archive)],
                LIBOS / "apps" / "http",
                b"LibOS HTTP finished",
                timeout,
                probe=partial(check_http, index_body=HTTP_MEMORY_BODY, archive=True),
            )
            print(f"Shared archive HTTP checks passed ({policy})", flush=True)

        def probe(process, log_path, deadline):
            wait_for_ready(process, log_path, deadline, b"bootarchive VFS checks passed")

        run_guest(
            ["make", "run_kernel", "CONSOLE=ttyS0", "QEMU_DISPLAY=none", "NETDEV=none", "MEM=1G",
             f"CARGO_OSDK_INITRAMFS_OPTION=--initramfs={archive}"],
            REPO, None, timeout, probe=probe,
        )
        print("Shared archive Linux VFS checks passed", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--libos-only", action="store_true", help="skip the Linux ABI boot")
    parser.add_argument("--bootarchive-only", action="store_true", help="test the same archive in HTTP and Linux VFS")
    parser.add_argument("--udp-multi-socket-only", action="store_true", help="test LibOS UDP readiness on two ports")
    parser.add_argument("--picoserve-only", action="store_true", help="run the picoserve port checks")
    parser.add_argument(
        "--compare-network-polling", action="store_true",
        help="run the same network probes with manual and background polling",
    )
    parser.add_argument(
        "--http-workload", action="store_true",
        help="measure repeated requests against persistent HTTP guests",
    )
    parser.add_argument(
        "--compare-file-lookups", action="store_true",
        help="check indexed and scanned HTTP file backends against the same archive",
    )
    parser.add_argument("--timeout", type=int, default=1200, help="seconds per build and boot")
    parser.add_argument("--report", type=Path, help="write measurements as JSON after the checks")
    parser.add_argument("--picoserve-wait-report", type=Path, help="measure both picoserve wait policies")
    parser.add_argument("--wait-repeats", type=int, default=3, help="guest boots per wait policy")
    parser.add_argument("--source-commit", help="commit of an exported source tree without Git metadata")
    parser.add_argument(
        "--tcg-clock", action="store_true",
        help="use q35 ACPI PM calibration for the picoserve TCG regression",
    )
    args = parser.parse_args()
    if args.tcg_clock and not args.picoserve_only:
        parser.error("--tcg-clock requires --picoserve-only")
    if args.timeout <= 0:
        parser.error("--timeout must be positive")
    if args.source_commit and args.report is None:
        parser.error("--source-commit requires --report")

    if args.bootarchive_only:
        check_shared_bootarchive(args.timeout)
        return

    if args.udp_multi_socket_only:
        run_guest(
            ["cargo", "osdk", "run", "--scheme", "multi-socket"],
            LIBOS / "apps" / "udp-echo",
            b"LibOS UDP multi-socket finished",
            args.timeout,
            probe=check_udp_multi_socket,
        )
        print("LibOS UDP multi-socket readiness and timeout recovery passed", flush=True)
        return

    if args.picoserve_wait_report is not None:
        if args.wait_repeats <= 0:
            parser.error("--wait-repeats must be positive")
        directory = LIBOS / "ports" / "picoserve"
        target_dir = directory / "target"
        trials = []
        for repeat in range(args.wait_repeats):
            policies = ("poll", "event") if repeat % 2 == 0 else ("event", "poll")
            for policy in policies:
                features = cargo_features(
                    "background-net", "wait-metrics", "poll-connection" if policy == "poll" else None,
                )
                output, results = run_guest(
                    [
                        "cargo", "osdk", "run", "--kcmd-args=loglevel=error",
                        "--qemu-args=-name guest=picoserve,debug-threads=on", *features,
                    ],
                    directory, None, args.timeout, probe=wait_measurement,
                )
                cumulative = dict(
                    (int(count), (int(polls), int(pending)))
                    for count, polls, pending in re.findall(rb"LibOS wait metrics (\d+) (\d+) (\d+)", output)
                )
                previous = (0, 0)
                for i, result in enumerate(results, 1):
                    current = cumulative[i * len(result["response_ns_after_last_fragment"])]
                    result["polls"] = current[0] - previous[0]
                    result["pending_polls"] = current[1] - previous[1]
                    previous = current
                size = inspect_elf(target_dir, "picoserve", [], ["aster_core::"])
                trials.append({"repeat": repeat, "policy": policy, "elf_bytes": size, "batches": results})
                print(f"measured picoserve wait policy {policy} (repeat {repeat + 1})", flush=True)
        args.picoserve_wait_report.write_text(
            json.dumps({"host_clock_ticks_per_second": os.sysconf("SC_CLK_TCK"), "trials": trials}, indent=2)
            + "\n",
            encoding="utf-8",
        )
        return

    if args.picoserve_only:
        if args.report is not None:
            parser.error("--picoserve-only does not write a native image report")
        modes = (False, True) if args.compare_network_polling else (False,)
        for background in modes:
            mode = "background" if background else "manual"
            features = cargo_features("background-net" if background else None)
            command = ["cargo", "osdk", "run", *features]
            if args.tcg_clock:
                command.extend([
                    "--release", "--qemu-args=-accel tcg",
                    "--kcmd-args=loglevel=warn", "--kcmd-args=libos.clock=q35-acpi-pm",
                ])
            output, _ = run_guest(
                command,
                LIBOS / "ports" / "picoserve",
                None,
                args.timeout,
                probe=check_picoserve,
            )
            if args.tcg_clock and b"LibOS q35 ACPI PM timer calibrated TSC" not in output:
                raise RuntimeError("picoserve did not use the q35 ACPI PM timer")
            print(f"picoserve completed shutdown, deadline, and 40 request checks ({mode})", flush=True)
        return

    metadata = subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"],
        cwd=REPO,
        text=True,
    )
    target_dir = Path(json.loads(metadata)["target_directory"])
    images = {}
    trace = ["--kcmd-args=libos.component_trace"] if args.report is not None else []

    guest_log, _ = run_guest(
        ["cargo", "osdk", "run", *trace],
        LIBOS / "apps" / "hello",
        b"Hello from Asterinas LibOS!",
        args.timeout,
    )
    inspect_elf(
        target_dir, "hello", ["aster_uart::"],
        ["aster_core::", "aster_network::", "aster_virtio::", "aster_virtio_net_iface::"]
    )
    print("Console boot and link checks passed", flush=True)
    if args.report is not None:
        images["console"] = record_image(target_dir, "aster-libos-hello", guest_log)

    required = ("aster_virtio::device::network::", "aster_bigtcp::", "aster_virtio_net_iface::")
    excluded = ("aster_core::", "aster_virtio::device::block::", "aster_virtio::device::filesystem::")
    modes = (False, True) if args.compare_network_polling else (False,)
    for background, tcp in product(modes, (False, True)):
        features = cargo_features("tcp" if tcp else None, "background-net" if background else None)
        guest_log, _ = run_guest(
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

    file_symbols = ("aster_libos::files::boot::BootFiles", "cpio_decoder::")
    file_body = HTTP_MEMORY_BODY if args.report is not None or args.http_workload else HTTP_FILE_BODY
    with tempfile.TemporaryDirectory(prefix="asterinas-libos-http-") as temporary:
        fixture = Path(temporary)
        index = fixture / "index.html"
        index.write_bytes(file_body)
        index.chmod(0o644)
        os.utime(index, (0, 0))
        # GNU cpio stores the inode's data under the last of its linked names.
        (fixture / "linked-index.html").hardlink_to(index)
        (fixture / "assets").mkdir()
        (fixture / "assets/about.txt").write_bytes(HTTP_ABOUT_BODY)
        (fixture / "empty.txt").touch()
        for path in ("assets/about.txt", "empty.txt"):
            (fixture / path).chmod(0o644)
            os.utime(fixture / path, (0, 0))
        archive = fixture / "files.cpio"
        with archive.open("wb") as output:
            subprocess.run(
                ["cpio", "-o", "-H", "newc", "--reproducible", "--owner=0:0"], cwd=fixture,
                input=b"index.html\nlinked-index.html\nassets/about.txt\nempty.txt\n",
                stdout=output, check=True,
            )

        profiles = ("memory", "archive", "archive-scan") if args.compare_file_lookups else ("memory", "archive")
        for background, profile in product(modes, profiles):
            files = profile != "memory"
            features = cargo_features(
                "scan-files" if profile == "archive-scan" else "files" if files else None,
                "background-net" if background else None,
                "persistent" if args.http_workload else None,
            )
            if files:
                features.extend(["--initramfs", str(archive)])
            guest_log, workload = run_guest(
                ["cargo", "osdk", "run", *features, *trace],
                LIBOS / "apps" / "http",
                None if args.http_workload else b"LibOS HTTP finished",
                args.timeout,
                probe=partial(
                    check_http,
                    index_body=file_body if files else HTTP_MEMORY_BODY,
                    sustained=args.http_workload,
                    archive=files,
                ),
            )
            size = inspect_elf(
                target_dir, "http",
                required + TCP_SYMBOLS + (file_symbols if files else ())
                + (BACKGROUND_SYMBOLS if background else ()),
                excluded + (() if files else file_symbols) + (() if background else BACKGROUND_SYMBOLS),
            )
            mode = "background" if background else "manual"
            print(f"HTTP response and link checks passed ({profile}, {mode}, {size} ELF bytes)", flush=True)
            if workload is not None:
                print(f"Persistent HTTP ({profile}, {mode}): {workload}", flush=True)
            if args.report is not None:
                suffix = "-background" if background else ""
                image = record_image(target_dir, "aster-libos-http", guest_log)
                image["http_file_setup_ticks"] = http_file_setup_ticks(guest_log)
                if workload is not None:
                    image["http_workload"] = workload
                images[f"http-{profile}{suffix}"] = image

    if args.compare_network_polling:
        for background in modes:
            features = cargo_features("persistent", "background-net" if background else None)
            run_guest(
                ["cargo", "osdk", "run", *features, *trace],
                LIBOS / "apps" / "http",
                None,
                args.timeout,
                probe=check_http_timeout,
            )
            mode = "background" if background else "manual"
            print(f"HTTP timeout and queued request checks passed ({mode})", flush=True)

    if not args.libos_only:
        guest_log, _ = run_guest(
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
