#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
# Local-development OSDK embeds its own source path at compile time.
unset CARGO_TARGET_DIR
export OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
cargo build --locked --manifest-path ../osdk/Cargo.toml
export PATH="$PWD/../osdk/target/debug:$PATH"
out=${1:-target/regression}
python3 audit.py
mkdir -p "$out"
python3 tests/boundary.py | tee "$out/boundary.txt"
# OSDK generates its own Cargo workspace. Seed it with the kernel's
# versions, then let Cargo add the boot package and two allocators.
# OSDK hard-links the staging ELF to a cached Cargo executable. When
# switching features, detach that one staging name before OSDK copies.
build_image() {
    local staging=target/osdk/aster-iot-osdk-bin.elf
    if [[ -f $staging ]]; then unlink "$staging"; fi
    cargo osdk build "$@"
}
boot=target/osdk/aster-iot-run-base
build_image > "$out/bootstrap.build" 2>&1 || { tail -60 "$out/bootstrap.build"; exit 1; }
# Invalidate executables left by older runs that reused the staging link.
touch "$boot/src/main.rs"
cp Cargo.lock "$boot/Cargo.lock"
cargo metadata --offline --format-version 1 --manifest-path "$boot/Cargo.toml" >/dev/null
python3 audit.py --boot | tee "$out/dependencies.txt"
cp "$boot/Cargo.lock" "$out/boot.lock"
bin=target/osdk/aster-iot/aster-iot-osdk-bin
echo "image text data bss iso" > "$out/sizes.txt"
for policy in fifo priority; do
    for role in base actuator monitor gateway gateway-single; do
        name=$out/$policy-$role
        features=${role/-/,}
        if [[ $role == base ]]; then features=""; fi
        if [[ $policy == priority ]]; then features="${features:+$features,}priority"; fi
        echo "Building $name"
        build_image --features "$features" > "$name.build" 2>&1 || { tail -60 "$name.build"; exit 1; }
        cmp "$out/boot.lock" "$boot/Cargo.lock"
        if [[ $policy-$role == fifo-base ]]; then
            sha256sum "$bin" > "$out/base.sha256"
        fi
        cp "$bin.iso" "$name.iso"
        nm -n -C "$bin" | gzip -n > "$name.symbols.gz"
        size "$bin" | awk -v name="$policy-$role" -v iso="$(stat -c%s "$bin.iso")" 'NR==2 {print name,$1,$2,$3,iso}' >> "$out/sizes.txt"
    done
done
# Return to the first configuration with a warm cache after all switches.
build_image > "$out/repeat.build" 2>&1 || { tail -60 "$out/repeat.build"; exit 1; }
sha256sum --check "$out/base.sha256"
cmp "$out/boot.lock" "$boot/Cargo.lock"
build_image --features slice > "$out/slice.build" 2>&1 || { tail -60 "$out/slice.build"; exit 1; }
cmp "$out/boot.lock" "$boot/Cargo.lock"
size "$bin" | awk -v iso="$(stat -c%s "$bin.iso")" 'NR==2 {print "fifo-base-slice",$1,$2,$3,iso}' >> "$out/sizes.txt"
cp "$bin.iso" "$out/fifo-base-slice.iso"
nm -n -C "$bin" | gzip -n > "$out/fifo-base-slice.symbols.gz"
for mix in monitor,actuator monitor,gateway actuator,gateway monitor,actuator,gateway; do
    log="$out/invalid-$mix.build"
    if build_image --features "$mix" > "$log" 2>&1; then
        echo "invalid role mix was accepted: $mix" >&2
        exit 1
    fi
    grep -q "select exactly one IoT role" "$log"
    echo "REJECT $mix"
done
for mix in single priority,slice; do
    log="$out/invalid-$mix.build"
    if build_image --features "$mix" > "$log" 2>&1; then exit 1; fi
    grep -Eq "single requires gateway|time slicing requires FIFO" "$log"
    echo "REJECT $mix"
done
python3 tests/verify.py "$out" | tee "$out/verification.txt"
python3 board.py "$out"
