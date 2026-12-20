#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run after check.sh using the same audited boot lock.
set -euo pipefail
cd "$(dirname "$0")"
out=${1:-target/matrix}
control=${2:-target/pre}
export PATH="$PWD/../osdk/target/debug:$PATH"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
unset CARGO_TARGET_DIR
mkdir -p "$out"
rustc --edition=2024 --test tests/admission.rs -o "$out/admission"
"$out/admission"
boot=target/osdk/aster-iot-run-base
bin=target/osdk/aster-iot/aster-iot-osdk-bin
printf 'image text data bss iso\n' > "$out/sizes.txt"
for policy in fifo priority; do
    for n in 1 2; do
        for queue in shared reserved; do
            opts=mixed,segmented
            if [[ $policy == priority ]]; then opts+=,priority; fi
            if [[ $n == 2 ]]; then opts+=,dual; fi
            if [[ $queue == reserved ]]; then opts+=,reserved; fi
            name=$policy-$n-$queue
            echo "Building $name $opts"
            stage=target/osdk/aster-iot-osdk-bin.elf
            if [[ -f $stage ]]; then unlink "$stage"; fi
            cargo osdk build --features "$opts" > "$out/$name.build" 2>&1 || { tail -40 "$out/$name.build"; exit 1; }
            cmp "$control/boot.lock" "$boot/Cargo.lock"
            cp "$bin.iso" "$out/$name.iso"
            size "$bin" | awk -v name="$name" -v iso="$(stat -c%s "$bin.iso")" 'NR==2 {print name,$1,$2,$3,iso}' >> "$out/sizes.txt"
        done
    done
done
python3 audit.py --boot
for name in fifo-1-shared fifo-1-reserved priority-1-reserved priority-1-shared fifo-2-reserved fifo-2-shared priority-2-shared priority-2-reserved; do
    python3 tests/mixed.py "$out" "$name"
done
python3 tests/summarize.py "$out" | tee "$out/summary.txt"
