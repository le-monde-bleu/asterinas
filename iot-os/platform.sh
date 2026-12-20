# SPDX-License-Identifier: MPL-2.0
# Shared by all four suites. Run different targets in separate build trees.
export IOT_ARCH=${IOT_ARCH:-x86_64}
case "$IOT_ARCH" in
    x86_64)
        target_args=()
        image_ext=iso
        ;;
    aarch64)
        target_args=(--scheme arm --target-arch aarch64)
        image_ext=qemu_bin
        ;;
    *) echo "Unsupported IOT_ARCH: $IOT_ARCH" >&2; exit 2 ;;
esac
bin=target/osdk/aster-iot/aster-iot-osdk-bin
if [[ $IOT_ARCH == aarch64 ]]; then bin=target/osdk/aster-iot-osdk-bin.elf; fi
