#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run after check.sh or cross.sh, using its matching per-target boot lock.
set -euo pipefail
cd "$(dirname "$0")"
export IOT_ARCH=${1:?target architecture}
source ./platform.sh
export IOT_ARM_ICOUNT=${IOT_ARM_ICOUNT:-1}
out=${2:-target/composed}
control=${3:-target/pre}
mkdir -p "$out"
export PATH="$PWD/../osdk/target/debug:$PATH" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
unset CARGO_TARGET_DIR
rustc --edition=2024 --crate-type=lib --crate-name iot_api crates/api/src/lib.rs --out-dir "$out"
rustc --edition=2024 --crate-type=lib --crate-name iot_components crates/components/src/lib.rs --out-dir "$out" --extern iot_api="$out/libiot_api.rlib"
rustc --edition=2024 -O --test tests/policies.rs -L "$out" --extern iot_api="$out/libiot_api.rlib" --extern iot_components="$out/libiot_components.rlib" -o "$out/policies"
"$out/policies" | tee "$out/host.txt"
boot=target/osdk/aster-iot-run-base
if ! cmp -s "$control/boot.lock" "$boot/Cargo.lock"; then cp "$control/boot.lock" "$boot/Cargo.lock"; fi
build(){
    local stage=target/osdk/aster-iot-osdk-bin.elf
    if [[ -f $stage ]]; then unlink "$stage"; fi
    cargo osdk build "${target_args[@]}" --features "$1"
}
echo "name features text data bss span slack" > "$out/sizes.txt"
run(){
    local name=$1 features=$2
    echo "Building $name"
    build "$features" > "$out/$name.build" 2>&1 || { tail -50 "$out/$name.build"; exit 1; }
    cmp "$control/boot.lock" "$boot/Cargo.lock"
    cp "$boot_file" "$out/$name.$image_ext"
    local span
    span=$(nm "$bin" | awk '$3=="iot_image"{print $1}')
    [[ -n $span ]]
    span=$((16#$span))
    size "$bin" | awk -v name="$name" -v f="$features" -v s="$span" 'NR==2 {print name,f,$1,$2,$3,s,3145728-s}' >> "$out/sizes.txt"
    python3 tests/replay.py "$out" "$name" "$features"
}
for policy in parity levels quantum3 slice; do
    for model in worker inline; do
        for heap in dense heap-slab heap-pages; do
            f=actuator,$policy,$heap,heap-check
            if [[ $model == worker ]]; then f+=,thread-events; fi
            run "$policy-$model-$heap" "$f"
        done
    done
done
for heap in dense heap-slab; do
    for placement in buddy first reverse best-fit worst-fit; do
        f=gateway,levels,ring,$heap,heap-check
        if [[ $placement != first ]]; then f+=,$placement; fi
        run "gateway-$placement-$heap" "$f"
    done
done
run monitor-worker monitor,thread-events,wait-oldest,dense,heap-check
run monitor-inline monitor,levels,dense,heap-check
for f in thread-events levels,exit-fifo best-fit,worst-fit reverse,worst-fit buddy,reverse dense,heap-pages; do
    if build "$f" > "$out/$f.build" 2>&1; then exit 1; fi
    case "$f" in
        thread-events) why="thread-events requires event role";;
        levels,exit-fifo) why="levels owns exit selection";;
        dense,heap-pages) why="select only one global heap";;
        *) why="select one placement";;
    esac
    grep -Fq "$why" "$out/$f.build"
    echo "REJECT $f"
done
python3 audit.py --boot
