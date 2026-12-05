# SPDX-License-Identifier: MPL-2.0

"""Export and boot an x86_64 LibOS storage image without a build workspace."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib


IMAGE = "libos.iso"
MANIFEST = "release.json"


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def export_release(bundle, output, profile, revision):
    with (bundle / "bundle.toml").open("rb") as source:
        metadata = tomllib.load(source)
    if metadata["action"] != "Run":
        raise ValueError("export requires a Run bundle from cargo osdk build")
    config = metadata["config"]
    run = config["run"]
    boot = run["boot"]
    image = metadata["vm_image"]
    if config["target_arch"] != "x86_64" or boot["method"] != "grub-rescue-iso":
        raise ValueError("expected an x86_64 OSDK GRUB ISO bundle")
    features = run["build"]["features"]
    if set(features) & {"ramfs", "ext2"} != {profile}:
        raise ValueError(f"the OSDK bundle did not select exactly the {profile} storage profile")
    artifact = Path(image["path"])
    if artifact.name != str(artifact) or artifact.suffix != ".iso":
        raise ValueError("expected an ISO file inside the OSDK bundle")
    artifact = bundle / artifact
    if artifact.stat().st_size != image["size"]:
        raise ValueError("the ISO size differs from OSDK's bundle record")
    if output.exists() or output.is_symlink():
        raise ValueError(f"release directory already exists: {output}")

    # Export runs in the development checkout. The copied runtime has no
    # dependency on the checkout or on the tools used for this build report.
    from smoke_test import record_image

    build = record_image(bundle.parent.parent, bundle.name)
    packages = {line.split()[0] for line in build["target_packages"]}
    selected = {"ostd", f"aster-{profile}"}
    excluded = {"aster-core", "aster-ext2", "aster-block"} if profile == "ramfs" else {
        "aster-core", "aster-ramfs",
    }
    if profile == "ext2":
        selected.add("aster-block")
    if not selected <= packages or packages & excluded:
        raise ValueError("the image's resolved dependency graph disagrees with the export profile")
    with tempfile.TemporaryDirectory(dir=output.parent, prefix=".libos-release-") as temporary:
        release = Path(temporary) / "release"
        release.mkdir()
        shutil.copyfile(artifact, release / IMAGE)
        shutil.copyfile(Path(__file__), release / "release.py")
        manifest = {
            "format_version": 1,
            "source_revision": revision,
            "target_arch": "x86_64",
            "profile": profile,
            "cargo_features": features,
            "kernel_command_line": boot["kcmdline"],
            "boot_protocol": config["run"]["grub"]["boot_protocol"],
            "image_sha256": digest(release / IMAGE),
            "image_size": image["size"],
            "qemu": {"machine": "q35", "accelerator": "kvm", "memory_mib": 512, "vcpus": 1},
            "external_disk": "virtio-blk-raw" if profile == "ext2" else None,
        }
        (release / MANIFEST).write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
        toolchain_env = dict(os.environ)
        toolchain_env.pop("RUSTUP_TOOLCHAIN", None)
        build_workspace = bundle.with_name(f"{bundle.name}-run-base")
        build["rustc"] = subprocess.check_output(
            ["rustc", "-V"], cwd=build_workspace, env=toolchain_env, text=True,
        ).strip()
        (release / "build.json").write_text(json.dumps(build, indent=2) + "\n", encoding="utf-8")
        release.rename(output)


def run_release(release, firmware, disk):
    manifest = json.loads((release / MANIFEST).read_text(encoding="utf-8"))
    if manifest["format_version"] != 1 or manifest["target_arch"] != "x86_64":
        raise ValueError("unsupported release format or architecture")
    platform = manifest["qemu"]
    if platform != {"machine": "q35", "accelerator": "kvm", "memory_mib": 512, "vcpus": 1}:
        raise ValueError("unsupported QEMU platform in release manifest")
    disk_type = manifest["external_disk"]
    if disk_type not in (None, "virtio-blk-raw") or (disk is not None) != (disk_type is not None):
        raise ValueError("the supplied disk does not match the release manifest")
    if not firmware.is_file() or (disk is not None and not disk.is_file()):
        raise ValueError("firmware and any supplied disk must be existing files")
    image = release / IMAGE
    if image.stat().st_size != manifest["image_size"] or digest(image) != manifest["image_sha256"]:
        raise ValueError("release image checksum or size mismatch")
    command = [
        "qemu-system-x86_64", "-machine", "q35,accel=kvm", "-cpu", "host", "-m", "512M",
        "-smp", "1", "-bios", str(firmware), "-display", "none", "-monitor", "none",
        "-serial", "stdio", "-nic", "none", "-no-reboot", "-boot", "d", "-cdrom", str(image),
        "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04",
    ]
    if disk is not None:
        # QEMU's -drive parser treats a doubled comma as part of a value.
        disk_path = str(disk.resolve()).replace(",", ",,")
        command.extend([
            "-drive", f"file={disk_path},format=raw,if=none,id=storage",
            "-device", "virtio-blk-pci,drive=storage,disable-legacy=on",
        ])
    result = subprocess.run(command, check=False)
    return {33: 0, 65: 1}.get(result.returncode, 1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subcommands = parser.add_subparsers(dest="command", required=True)
    export = subcommands.add_parser("export", help="package an existing OSDK ISO bundle")
    export.add_argument("bundle", type=Path)
    export.add_argument("output", type=Path)
    export.add_argument("--profile", choices=("ramfs", "ext2"), required=True)
    export.add_argument("--revision", required=True)
    run = subcommands.add_parser("run", help="boot a previously exported release")
    run.add_argument("release", type=Path)
    run.add_argument("--ovmf", type=Path, required=True)
    run.add_argument("--disk", type=Path)
    args = parser.parse_args()
    try:
        if args.command == "export":
            export_release(args.bundle, args.output, args.profile, args.revision)
        else:
            return run_release(args.release, args.ovmf, args.disk)
    except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
        parser.exit(2, f"{error}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
