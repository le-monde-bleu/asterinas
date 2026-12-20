#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
set -euo pipefail
cd "$(dirname "$0")"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
# Local-development OSDK embeds its own source path at compile time.
unset CARGO_TARGET_DIR
source ./platform.sh
export OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
cargo build --locked --manifest-path ../osdk/Cargo.toml
export PATH="$PWD/../osdk/target/debug:$PATH"
out=${1:-target/regression}
python3 audit.py
mkdir -p "$out"
python3 tests/layout.py | tee "$out/layout.txt"
python3 tests/combinations.py | tee "$out/combinations.txt"
python3 tests/boundary.py | tee "$out/boundary.txt"
# OSDK generates its own Cargo workspace. Seed it with the kernel's
# versions, then let Cargo add the boot package and two allocators.
# OSDK hard-links the staging ELF to a cached Cargo executable. When
# switching features, detach that one staging name before OSDK copies.
build_image() {
    local staging=target/osdk/aster-iot-osdk-bin.elf
    if [[ -f $staging ]]; then unlink "$staging"; fi
    cargo osdk build "${target_args[@]}" "$@"
}
boot=target/osdk/aster-iot-run-base
build_image > "$out/bootstrap.build" 2>&1 || { tail -60 "$out/bootstrap.build"; exit 1; }
# Invalidate executables left by older runs that reused the staging link.
touch "$boot/src/main.rs"
cp Cargo.lock "$boot/Cargo.lock"
cargo metadata --offline --format-version 1 --manifest-path "$boot/Cargo.toml" >/dev/null
python3 audit.py --boot | tee "$out/dependencies.txt"
cp "$boot/Cargo.lock" "$out/boot.lock"
echo "image text data bss boot_bytes" > "$out/sizes.txt"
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
        cp "$bin.$image_ext" "$name.$image_ext"
        nm -n -C "$bin" | gzip -n > "$name.symbols.gz"
        size "$bin" | awk -v name="$policy-$role" -v iso="$(stat -c%s "$bin.$image_ext")" 'NR==2 {print name,$1,$2,$3,iso}' >> "$out/sizes.txt"
    done
done
# Return to the first configuration with a warm cache after all switches.
build_image > "$out/repeat.build" 2>&1 || { tail -60 "$out/repeat.build"; exit 1; }
sha256sum --check "$out/base.sha256"
cmp "$out/boot.lock" "$boot/Cargo.lock"
build_image --features slice > "$out/slice.build" 2>&1 || { tail -60 "$out/slice.build"; exit 1; }
cmp "$out/boot.lock" "$boot/Cargo.lock"
size "$bin" | awk -v iso="$(stat -c%s "$bin.$image_ext")" 'NR==2 {print "fifo-base-slice",$1,$2,$3,iso}' >> "$out/sizes.txt"
cp "$bin.$image_ext" "$out/fifo-base-slice.$image_ext"
nm -n -C "$bin" | gzip -n > "$out/fifo-base-slice.symbols.gz"
# Single-factor images and a combined Gateway, using the same OSDK boot graph.
for variant in priority-base-exit priority-base-passive fifo-base-counted fifo-gateway-reverse priority-gateway-combined fifo-base-ring priority-base-ring priority-gateway-ring \
    fifo-base-pages fifo-base-slab fifo-base-cache fifo-base-spread fifo-base-small \
    fifo-base-plain priority-gateway-heap; do
    case $variant in
        fifo-base-pages) features=heap-pages,heap-check ;;
        fifo-base-slab) features=heap-slab,heap-check ;;
        fifo-base-cache) features=heap-cache,heap-check ;;
        fifo-base-spread) features=heap-spread,heap-check ;;
        fifo-base-small) features=heap-small,heap-check ;;
        fifo-base-plain) features=heap-slab ;;
        priority-gateway-heap) features=gateway,priority,ring,heap-cache,heap-spread ;;
        fifo-base-ring) features=ring ;;
        priority-base-ring) features=priority,ring ;;
        priority-gateway-ring) features=gateway,priority,ring ;;
        priority-base-exit) features=priority,exit-fifo ;;
        priority-base-passive) features=priority,passive ;;
        fifo-base-counted) features=counted ;;
        fifo-gateway-reverse) features=gateway,reverse ;;
        priority-gateway-combined) features=gateway,reverse,priority,exit-fifo,passive,counted ;;
    esac
    echo "Building $variant"
    build_image --features "$features" > "$out/$variant.build" 2>&1 || { tail -60 "$out/$variant.build"; exit 1; }
    cmp "$out/boot.lock" "$boot/Cargo.lock"
    size "$bin" | awk -v variant="$variant" -v iso="$(stat -c%s "$bin.$image_ext")" 'NR==2 {print variant,$1,$2,$3,iso}' >> "$out/sizes.txt"
    cp "$bin.$image_ext" "$out/$variant.$image_ext"
    nm -n -C "$bin" | gzip -n > "$out/$variant.symbols.gz"
done
for mix in monitor,actuator monitor,gateway actuator,gateway monitor,actuator,gateway; do
    log="$out/invalid-$mix.build"
    if build_image --features "$mix" > "$log" 2>&1; then
        echo "invalid role mix was accepted: $mix" >&2
        exit 1
    fi
    grep -q "select exactly one IoT role" "$log"
    echo "REJECT $mix"
done
for mix in single priority,slice reverse passive exit-fifo heap-pages,heap-cache heap-check; do
    log="$out/invalid-$mix.build"
    if build_image --features "$mix" > "$log" 2>&1; then exit 1; fi
    case $mix in
        single) expected="single requires gateway" ;;
        priority,slice) expected="time slicing requires FIFO" ;;
        reverse) expected="reverse requires gateway" ;;
        passive|exit-fifo) expected="priority hooks require priority" ;;
        heap-pages,heap-cache) expected="select only one global heap" ;;
        heap-check) expected="heap-check requires a custom heap" ;;
    esac
    grep -Fq "$expected" "$log" || { tail -40 "$log"; exit 1; }
    echo "REJECT $mix"
done
python3 tests/verify.py "$out" | tee "$out/verification.txt"
python3 tests/heap_probe.py "$out" | tee "$out/heap.txt"
python3 board.py "$out"
