# SPDX-License-Identifier: MPL-2.0

"""Verify the two UDP polling providers and runtime device readiness."""

import argparse
import json
from pathlib import Path

from smoke_test import (
    BACKGROUND_SYMBOLS, LIBOS, REPO, command_output, inspect_elf, record_image,
    run_guest, wait_for_udp,
)


APP = "aster-libos-udp-echo"
DEVICE_MISSING = "LibOS UDP echo missing VirtIO network device"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path)
    parser.add_argument("--timeout", type=int, default=600)
    args = parser.parse_args()
    if args.timeout <= 0:
        parser.error("--timeout must be positive")

    target = Path(json.loads(command_output(
        "cargo", "metadata", "--format-version", "1", "--no-deps", directory=REPO,
    ))["target_directory"])
    reports = {}
    required = ("aster_virtio_net_iface::", "aster_bigtcp::")
    excluded = ("aster_core::", "aster_virtio::device::block::")
    for profile, flags in (("manual", []), ("background", ["--features", "background-net"])):
        guest_log, _ = run_guest(
            ["cargo", "osdk", "run", "--qemu-args=-accel kvm",
             "--kcmd-args=libos.component_trace", *flags],
            LIBOS / "apps/udp-echo", b"LibOS UDP echo finished", args.timeout,
            probe=wait_for_udp,
        )
        background = profile == "background"
        inspect_elf(target, "udp-echo",
                    required + (BACKGROUND_SYMBOLS if background else ()),
                    excluded + (() if background else BACKGROUND_SYMBOLS))
        report = record_image(target, APP, guest_log)
        packages = {line.split()[0] for line in report["target_packages"]}
        if "aster-core" in packages or not {"ostd", "aster-virtio-net-iface"} <= packages:
            raise RuntimeError(f"unexpected network profile dependencies: {sorted(packages)}")
        if ("aster-event-wait" in packages) != background:
            raise RuntimeError(f"event-wait dependency disagrees with polling profile {profile}")
        reports[profile] = report

    # Keep the same feature selection and omit the VirtIO device at boot.
    run_guest(
        ["cargo", "osdk", "run", "--qemu-args=-accel kvm", "--features", "background-net",
         "--scheme", "no-device"], LIBOS / "apps/udp-echo", DEVICE_MISSING.encode(),
        args.timeout, expected_status=1,
    )
    reports["runtime_missing_device"] = DEVICE_MISSING
    if args.report:
        args.report.write_text(json.dumps(reports, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
