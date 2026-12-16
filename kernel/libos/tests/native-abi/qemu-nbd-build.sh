#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Build a paired QEMU 10.2.1 control and candidate without installing either.
# Requires an extracted, pristine QEMU release tree and its build dependencies.
set -euo pipefail
source_dir=$(realpath -e -- "$1")
mkdir -- "$2"
output=$(realpath -e -- "$2")
tests=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
test "$(cat "$source_dir/VERSION")" = 10.2.1
cd "$output"
"$source_dir/configure" --target-list=x86_64-softmmu --disable-docs --disable-gtk --disable-sdl --disable-werror --enable-kvm >configure.log 2>&1
ninja -j"${BUILD_JOBS:-5}" qemu-system-x86_64 >baseline-build.log 2>&1
cp qemu-system-x86_64 qemu-base
(cd "$source_dir" && patch --dry-run -p1 <"$tests/qemu-nbd-retire.patch" && patch -p1 <"$tests/qemu-nbd-retire.patch") >patch.log 2>&1
ninja -j"${BUILD_JOBS:-5}" qemu-system-x86_64 >fixed-build.log 2>&1
cp qemu-system-x86_64 qemu-fixed
sha256sum qemu-base qemu-fixed >binaries.sha256
