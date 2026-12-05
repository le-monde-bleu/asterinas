# SPDX-License-Identifier: MPL-2.0

"""Run cold picoserve instances from one external-app OSDK bundle."""

import argparse
import json
import os
from pathlib import Path
from statistics import median
import shlex
import signal
import subprocess
import sys
import tomllib

from http_file_bench import digest, measure, record_run, save_report
from http_polling_comparison import TAP_RUN
from http_release_test import GUEST_ADDRESS
from smoke_test import command_output

FILE_PATH = "/32768bytes.html"
FILE_SIZE = 32 * 1024


def measure_instance(command, directory, count):
    pattern = b"abcdefghijklmnopqrstuvwxyz"
    body = (pattern * (FILE_SIZE // len(pattern) + 1))[:FILE_SIZE]
    request = (
        f"GET {FILE_PATH} HTTP/1.1\r\nHost: {GUEST_ADDRESS[0]}\r\nConnection: close\r\n\r\n"
    ).encode()
    return measure(
        command, directory, [(FILE_PATH, request, body)] * count,
        address=GUEST_ADDRESS, ready_marker=b"LibOS picoserve ready", trace=True,
    )


def image_config(path, bundle):
    run = bundle["config"]["run"]
    architecture = bundle["config"]["target_arch"]
    target = f"{architecture}-unknown-none"
    workspace = path.with_name(f"{path.name}-run-base")
    features = run["build"]["features"]
    tree = ["cargo", "tree", "--locked", "--target", target, "--prefix", "none",
            "--format", "{p}", "-e", "normal,no-proc-macro"]
    if features:
        tree.extend(["--features", ",".join(features)])
    if run["build"]["no_default_features"]:
        tree.append("--no-default-features")
    for override in run["build"]["override_configs"]:
        tree.extend(["--config", override])
    return {
        "target": target, "features": features, "kernel_arguments": run["boot"]["kcmdline"],
        "qemu": run["qemu"], "boot_method": run["boot"]["method"],
        "build": run["build"],
        "kernel_rustflags": bundle.get("kernel_rustflags"),
        "target_packages": sorted(set(command_output(*tree, directory=workspace).splitlines())),
        "lock_sha256": digest(workspace / "Cargo.lock"),
    }


def isolated_trial(command, directory, count):
    with subprocess.Popen(
        ["unshare", "--net", "--", "sh", "-eu", "-c", TAP_RUN, "tap",
         sys.executable, str(Path(__file__).resolve()), "--trial", str(count),
         "--", str(directory), *command], stdout=subprocess.PIPE, text=True,
        start_new_session=True,
    ) as child:
        try:
            raw, _ = child.communicate()
        finally:
            if child.poll() is None:
                os.killpg(child.pid, signal.SIGTERM)
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.killpg(child.pid, signal.SIGKILL)
                    child.wait()
        if child.returncode != 0:
            raise RuntimeError(f"{directory.name}: trial exited with status {child.returncode}")
    return json.loads(raw)


def run(bundle_path, output, counts, repeats, source_commit):
    with (bundle_path / "bundle.toml").open("rb") as source:
        bundle = tomllib.load(source)
    qemu = bundle["config"]["run"]["qemu"]
    qemu_args = shlex.split(qemu["args"])
    if not any(arg.startswith("tap,") for arg in qemu_args) or "kvm" not in qemu_args:
        raise ValueError("expected an OSDK bundle configured for TAP and KVM")
    iso = bundle_path / bundle["vm_image"]["path"]
    command = [qemu["path"], *qemu_args, "-cdrom", str(iso)]
    report = image_config(bundle_path, bundle)
    packages = {item.split()[0] for item in report["target_packages"]}
    if "aster-ramfs" not in packages or packages & {"aster-core", "aster-block", "aster-ext2"}:
        raise ValueError("expected a native RAMFS image without disk services")
    output.mkdir()
    image_digest = digest(iso)
    with record_run(output / "progress.json") as progress:
        runs = progress["trials"]
        progress["images"] = {"guest": {**report, "sha256": image_digest}}
        progress["status"] = "running"
        for repeat in range(repeats):
            rotation = repeat % len(counts)
            for count in counts[rotation:] + counts[:rotation]:
                directory = output / f"r{repeat + 1}-{count}"
                directory.mkdir()
                progress["active_trial"] = directory.name
                result = isolated_trial(command, directory, count)
                save_report(directory / "timings.json", result)
                runs.append({"repeat": repeat + 1, "count": count, **result})
                progress.pop("active_trial")
        if image_digest != digest(iso):
            raise ValueError("the boot image changed during the experiment")
        progress["status"] = "complete"
        save_report(output / "progress.json", progress)
    summary = {}
    for count in counts:
        trials = [trial for trial in runs if trial["count"] == count]
        summary[count] = {
            key: median(trial[key] for trial in trials)
            for key in ("launch_to_ready_ns", "launch_to_first_ns", "launch_to_last_ns")
        }
        if count > 1:
            summary[count]["subsequent_request_median_ns"] = median(
                sample for trial in trials for sample in trial["requests_ns"][1:]
            )
    save_report(output / "summary.json", {
        "image_sha256": image_digest, "source_commit": source_commit, "image": report,
        "path": FILE_PATH, "body_bytes": FILE_SIZE, "client_concurrency": 1,
        "runs": runs, "medians_ns": summary,
    })


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path, nargs="?")
    parser.add_argument("output", type=Path, nargs="?", help="new directory for serial logs and results")
    parser.add_argument("--counts", type=int, nargs="+", default=[1, 16, 300])
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--source-commit", help="source revision recorded when building the bundle")
    if sys.argv[1:2] == ["--trial"]:
        if len(sys.argv) < 6 or sys.argv[3] != "--":
            parser.error("invalid internal trial arguments")
        count, _, directory, *command = sys.argv[2:]
        print(json.dumps(measure_instance(command, Path(directory), int(count))))
        return
    args = parser.parse_args()
    if args.bundle is None or args.output is None:
        parser.error("bundle and output paths are required")
    if args.repeats <= 0 or min(args.counts) <= 0 or len(set(args.counts)) != len(args.counts):
        parser.error("use positive repeats and distinct positive request counts")
    run(args.bundle.resolve(), args.output.resolve(), args.counts, args.repeats, args.source_commit)


if __name__ == "__main__":
    main()
