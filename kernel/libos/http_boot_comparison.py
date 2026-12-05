# SPDX-License-Identifier: MPL-2.0

"""Compare GRUB and VMM-direct launch using paired cold HTTP instances."""

import argparse
from pathlib import Path
import shlex
from statistics import median
import tomllib

from http_file_bench import digest, record_run, save_report
from http_instance_bench import image_config, isolated_trial

METRICS = ("launch_to_ready_ns", "launch_to_first_ns", "launch_to_last_ns")


def load_variant(path, method):
    with (path / "bundle.toml").open("rb") as source:
        bundle = tomllib.load(source)
    info = image_config(path, bundle)
    if info["boot_method"] != method:
        raise ValueError(f"expected {method} at {path}")
    qemu = info["qemu"]
    run = bundle["config"]["run"]
    if (bundle.get("initramfs") or run["boot"].get("initramfs")
            or qemu.get("bootdev_append_options") or qemu.get("with_daemons")
            or qemu.get("with_monitor")):
        raise ValueError("comparison requires default boot-device settings and no extra artifacts")
    arguments = shlex.split(qemu["args"])
    if "kvm" not in arguments or not any(arg.startswith("tap,") for arg in arguments):
        raise ValueError("expected TAP and KVM for both launch paths")
    if method == "vmm-direct":
        image = path / bundle["aster_bin"]["path"]
        artifact_args = ["-kernel", str(image), "-append", " ".join(info["kernel_arguments"])]
    else:
        image = path / bundle["vm_image"]["path"]
        artifact_args = ["-cdrom", str(image)]
    info.update({
        "sha256": digest(image), "bytes": image.stat().st_size,
        "boot_protocol": run["grub"]["boot_protocol"],
        "display_grub_menu": run["grub"]["display_grub_menu"],
    })
    return [qemu["path"], *arguments, *artifact_args], info, image


def matched_variants(grub, direct):
    variants = {
        "grub": load_variant(grub, "grub-rescue-iso"),
        "direct": load_variant(direct, "vmm-direct"),
    }
    metadata = {name: variant[1] for name, variant in variants.items()}
    a, b = metadata["grub"], metadata["direct"]
    for key in ("target", "build", "kernel_rustflags", "kernel_arguments", "lock_sha256"):
        if a[key] != b[key]:
            raise ValueError(f"boot comparison requires matching {key}")
    if (a["qemu"]["path"] != b["qemu"]["path"]
            or shlex.split(a["qemu"]["args"]) != shlex.split(b["qemu"]["args"])):
        raise ValueError("boot comparison requires identical QEMU settings before the boot artifact")

    def package_versions(info):
        return {tuple(item.split()[:2]) for item in info["target_packages"]}

    if package_versions(a) != package_versions(b):
        raise ValueError("boot comparison requires matching dependency versions")
    names = {item.split()[0] for item in a["target_packages"]}
    if "aster-ramfs" not in names or names & {"aster-core", "aster-ext2", "aster-block"}:
        raise ValueError("expected an independently assembled RAMFS image")
    return variants, metadata


def run(grub, direct, output, repeats):
    variants, metadata = matched_variants(grub, direct)
    output.mkdir()
    counts = (1, 16, 300)
    with record_run(output / "progress.json") as progress:
        progress["images"] = metadata
        progress["status"] = "running"
        pairs = progress["trials"]
        for repeat in range(repeats):
            for index, count in enumerate(counts):
                order = ("grub", "direct") if (repeat + index) % 2 == 0 else ("direct", "grub")
                trials = {}
                for name in order:
                    directory = output / f"r{repeat + 1}-{count}-{name}"
                    directory.mkdir()
                    progress["active_trial"] = directory.name
                    trials[name] = isolated_trial(variants[name][0], directory, count)
                    save_report(directory / "timings.json", trials[name])
                    progress.pop("active_trial")
                pairs.append({"repeat": repeat + 1, "count": count, "order": order, "runs": trials})
        for _, info, image in variants.values():
            if info["sha256"] != digest(image):
                raise ValueError("a boot image changed during measurement")
        progress["status"] = "complete"
        save_report(output / "progress.json", progress)
    changes = {
        count: {
            key: median(100 * (pair["runs"]["direct"][key] / pair["runs"]["grub"][key] - 1)
                        for pair in pairs if pair["count"] == count)
            for key in METRICS
        }
        for count in counts
    }
    save_report(output / "summary.json", {
        "images": metadata, "pairs": pairs,
        "median_paired_direct_vs_grub_change_percent": changes,
    })


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("grub", type=Path)
    parser.add_argument("direct", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--repeats", type=int, default=3)
    args = parser.parse_args()
    if args.repeats < 2:
        parser.error("at least two repetitions are required")
    run(args.grub.resolve(), args.direct.resolve(), args.output.resolve(), args.repeats)


if __name__ == "__main__":
    main()
