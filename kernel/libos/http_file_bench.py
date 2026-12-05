# SPDX-License-Identifier: MPL-2.0

"""Measure HTTP instance lifetime with scanned and indexed boot files in KVM."""

import argparse
from contextlib import contextmanager
import hashlib
import http.client
import json
import os
from pathlib import Path
import platform
import random
import shlex
import shutil
import signal
import socket
import subprocess
import tempfile
import threading
import time
import tomllib

from smoke_test import HTTP_ADDRESS, LIBOS, REPO, cargo_features, http_file_setup_ticks

FILE_COUNT = 512
BODY_BYTES = 4096


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def source_state(revision):
    if revision or not (REPO / ".git").exists():
        return {"source_commit": revision, "source_dirty": None}
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=REPO, text=True).strip()
    dirty = bool(subprocess.check_output(["git", "status", "--porcelain"], cwd=REPO))
    return {"source_commit": commit, "source_dirty": dirty}


def make_archive(directory):
    names = ["index.html", *(f"file-{i:04}.bin" for i in range(1, FILE_COUNT))]
    for index, name in enumerate(names):
        path = directory / name
        path.write_bytes(index.to_bytes(4, "little") * (BODY_BYTES // 4))
        path.chmod(0o644)
        os.utime(path, (0, 0))
    archive = directory / "files.cpio"
    with archive.open("wb") as output:
        subprocess.run(
            ["cpio", "-o", "-H", "newc", "--reproducible", "--owner=0:0"],
            input="\n".join(names) + "\n", text=True, cwd=directory, stdout=output, check=True,
        )
    with archive.open("rb") as source:
        listing = subprocess.check_output(["cpio", "-it"], stdin=source, text=True).splitlines()
    if listing != names:
        raise RuntimeError("unexpected archive order")
    return archive, (names[0], names[-1])


def build_image(directory, archive, backend):
    feature = "scan-files" if backend == "scan" else "files"
    command = [
        "cargo", "osdk", "build", "--release", "--output", str(directory),
        "--initramfs", str(archive), "--kcmd-args=loglevel=error",
        "--qemu-args=-accel kvm", "--qemu-args=-cpu host",
        *cargo_features("persistent", "background-net", feature),
    ]
    subprocess.run(command, cwd=LIBOS / "apps/http", check=True)
    bundle_dir = directory / "aster-libos-http"
    with (bundle_dir / "bundle.toml").open("rb") as source:
        bundle = tomllib.load(source)
    image = bundle_dir / bundle["vm_image"]["path"]
    qemu = bundle["config"]["run"]["qemu"]
    launch = [qemu["path"], *shlex.split(qemu["args"]), "-cdrom", str(image)]
    return launch, {
        "iso_sha256": digest(image), "iso_bytes": image.stat().st_size,
        "build": bundle["config"]["run"]["build"], "qemu_argv": launch[:-1] + ["<iso>"],
        "cargo_lock_sha256": digest(directory / "aster-libos-http-run-base/Cargo.lock"),
        "kcmdline": bundle["config"]["run"]["boot"]["kcmdline"],
    }


def tail_mask(count, tail_percent, repeat):
    """Use a common permutation within each paired block, nested across tail shares."""
    if tail_percent in (0, 100):
        return ("1" if tail_percent else "0") * count
    ranks = list(range(count))
    random.Random(repeat).shuffle(ranks)
    tail_count = count * tail_percent // 100
    return "".join("1" if rank < tail_count else "0" for rank in ranks)


def measure(command, directory, exchanges, *, address=HTTP_ADDRESS,
            ready_marker=b"LibOS HTTP ready", trace=False):
    log_path = directory / "serial.log"
    ready_event = threading.Event()
    ready = None
    events = []
    with log_path.open("wb", buffering=0) as log:
        started = time.monotonic_ns()
        with subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as guest:
            # Drain serial throughout the trial and wake the client on the ready line.
            def read_serial():
                nonlocal ready
                try:
                    for line in guest.stdout:
                        log.write(line)
                        observed = time.monotonic_ns()
                        if trace and b"LibOS " in line:
                            events.append({
                                "elapsed_ns": observed - started,
                                "message": line.decode(errors="replace").strip(),
                            })
                        if ready is None and ready_marker in line:
                            ready = observed
                            ready_event.set()
                finally:
                    ready_event.set()

            reader = None
            try:
                reader = threading.Thread(target=read_serial)
                reader.start()
                if not ready_event.wait(90) or ready is None:
                    raise RuntimeError("guest failed to become ready")
                samples = []
                first = None
                for name, request, body in exchanges:
                    before = time.monotonic_ns()
                    with socket.create_connection(address, timeout=10) as client:
                        client.sendall(request)
                        with http.client.HTTPResponse(client) as response:
                            response.begin()
                            contents = response.read()
                            finished = time.monotonic_ns()
                            if response.status != 200 or contents != body:
                                raise RuntimeError(f"incorrect HTTP response for {name}")
                            if trace:
                                finished = time.monotonic_ns()
                    samples.append(finished - before)
                    if first is None:
                        first = finished
                result = {
                    "launch_to_ready_ns": ready - started, "launch_to_first_ns": first - started,
                    "launch_to_last_ns": finished - started, "requests_ns": samples,
                }
                if trace:
                    result["serial_events"] = events.copy()
                else:
                    result["file_setup_tsc_ticks"] = http_file_setup_ticks(log_path.read_bytes())
                return result
            except (Exception, KeyboardInterrupt) as error:
                with log_path.open("rb") as source:
                    source.seek(max(0, log_path.stat().st_size - 3000))
                    error.add_note("Guest serial tail:\n" + source.read(3000).decode(errors="replace"))
                raise
            finally:
                guest.terminate()
                try:
                    guest.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    guest.kill()
                if reader is not None and reader.ident is not None:
                    reader.join()


def save_report(path, report):
    output = tempfile.NamedTemporaryFile(mode="w", dir=path.parent, delete=False, encoding="utf-8")
    pending = Path(output.name)
    try:
        with output:
            json.dump(report, output, indent=2)
            output.write("\n")
        os.replace(pending, path)
    finally:
        pending.unlink(missing_ok=True)


@contextmanager
def record_run(path):
    report = {"status": "building", "images": {}, "trials": []}
    with path.open("x", encoding="utf-8") as reserved:
        json.dump(report, reserved)

    def terminate(signum, frame):
        raise KeyboardInterrupt("benchmark received SIGTERM")

    previous = signal.signal(signal.SIGTERM, terminate)
    try:
        yield report
    except (Exception, KeyboardInterrupt) as error:
        report["failure"] = {"stage": report["status"], "error": repr(error)}
        if "active_trial" in report:
            report["failure"]["trial"] = report.pop("active_trial")
        if notes := getattr(error, "__notes__", None):
            report["failure"]["notes"] = notes
        report["status"] = "failed"
        try:
            save_report(path, report)
        except OSError as save_error:
            error.add_note(f"Could not save the failure report: {save_error}")
        raise
    finally:
        signal.signal(signal.SIGTERM, previous)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path, help="new JSON report path")
    parser.add_argument("--source-commit", help="guest source revision for an exported tree without Git metadata")
    parser.add_argument("--repeats", type=int, default=4, help="paired blocks per condition")
    parser.add_argument("--requests", type=int, nargs="+",
                        help="requests per guest (default: 1 64, or 1024 with --tail-percent)")
    workload = parser.add_mutually_exclusive_group()
    workload.add_argument("--tail-only", action="store_true", help="request only the last archive entry")
    workload.add_argument("--tail-percent", type=int, nargs="+", metavar="PCT",
                          help="exact percentages of tail requests: with 1024 use multiples of 25; "
                               "use --requests 1000 for any integer percentage")
    args = parser.parse_args()
    if args.requests is None:
        args.requests = [1024] if args.tail_percent else [1, 64]
    if args.repeats < 1:
        parser.error("--repeats must be positive")
    if min(args.requests) < 1 or len(set(args.requests)) != len(args.requests):
        parser.error("--requests must contain distinct positive counts")
    shares = args.tail_percent or ([100] if args.tail_only else [0, 100])
    if len(set(shares)) != len(shares) or any(p < 0 or p > 100 for p in shares):
        parser.error("--tail-percent must contain distinct integers from 0 through 100")
    if any(n * p % 100 for n in args.requests for p in shares):
        parser.error("each requested percentage must give a whole number of requests in every guest")
    source = source_state(args.source_commit)
    with record_run(args.report) as report, tempfile.TemporaryDirectory(prefix="http-file-bench-") as temp:
        report.update(source)
        directory = Path(temp)
        shutil.copyfile(REPO / "rust-toolchain.toml", directory / "rust-toolchain.toml")
        archive, paths = make_archive(directory)
        requests_by_file = []
        for path in paths:
            request = f"GET /{path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n".encode()
            requests_by_file.append((path, request, (directory / path).read_bytes()))
        selected_paths = []
        if min(shares) < 100:
            selected_paths.append(paths[0])
        if max(shares) > 0:
            selected_paths.append(paths[1])
        report.update({
            "archive_sha256": digest(archive), "archive_files": FILE_COUNT, "body_bytes": BODY_BYTES,
            "host_kernel": platform.release(), "repeats": args.repeats,
            "paths": selected_paths,
            "requests_per_guest": args.requests, "tail_percentages": shares,
            "script_sha256": digest(Path(__file__)),
            "rustc": subprocess.check_output(["rustc", "-Vv"], cwd=directory, text=True).strip(),
        })
        commands = {}
        for backend in ("scan", "index"):
            commands[backend], report["images"][backend] = build_image(directory / backend, archive, backend)
        for field in ("qemu_argv", "kcmdline", "cargo_lock_sha256"):
            if report["images"]["scan"][field] != report["images"]["index"][field]:
                raise RuntimeError(f"unmatched image configuration: {field}")
        report["qemu"] = subprocess.check_output([commands["scan"][0], "--version"], text=True).splitlines()[0]
        conditions = [(p, count) for p in shares for count in args.requests]
        report["status"] = "measuring"
        save_report(args.report, report)
        for repeat in range(args.repeats):
            rotation = repeat % len(conditions) if args.tail_percent else 0
            for slot in range(len(conditions)):
                index = (slot + rotation) % len(conditions)
                share, count = conditions[index]
                backends = ("scan", "index") if (repeat + index) % 2 == 0 else ("index", "scan")
                mask = tail_mask(count, share, repeat + 1)
                exchanges = [requests_by_file[int(bit)] for bit in mask]
                path = exchanges[0][0] if share in (0, 100) else None
                for backend in backends:
                    trial = {"repeat": repeat + 1, "backend": backend, "path": path, "count": count,
                             "tail_percent": share}
                    report["active_trial"] = trial
                    result = measure(commands[backend], directory, exchanges)
                    report["trials"].append({**trial, "tail_mask": mask, **result})
                    del report["active_trial"]
                    save_report(args.report, report)
                    print(repeat + 1, f"{share}% tail", count, backend, result["launch_to_last_ns"], flush=True)
        report["status"] = "complete"
        save_report(args.report, report)


if __name__ == "__main__":
    main()
