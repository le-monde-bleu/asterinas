#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Unsegmented control and two more paired single-worker trials.
set -euo pipefail
cd "$(dirname "$0")"
out=${1:-target/matrix}
control=${2:-target/pre}
export PATH="$PWD/../osdk/target/debug:$PATH"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
unset CARGO_TARGET_DIR
source ./platform.sh
stage=target/osdk/aster-iot-osdk-bin.elf
if [[ -f $stage ]]; then unlink "$stage"; fi
cargo osdk build "${target_args[@]}" --features mixed > "$out/whole.build" 2>&1
cmp "$control/boot.lock" target/osdk/aster-iot-run-base/Cargo.lock
mkdir -p "$out/whole"
cp "$bin.$image_ext" "$out/whole/fifo-1-whole.$image_ext"
size "$bin" | awk -v iso="$(stat -c%s "$bin.$image_ext")" 'NR==1 {print "image text data bss boot_bytes"} NR==2 {print "fifo-1-whole",$1,$2,$3,iso}' > "$out/whole/sizes.txt"
python3 tests/mixed.py "$out/whole" fifo-1-whole
python3 tests/summarize.py "$out/whole" | tee "$out/whole/summary.txt"
for pair in second third; do
    folder="$out/$pair"
    mkdir -p "$folder"
    grep -E "^(image |fifo-1-)" "$out/sizes.txt" > "$folder/sizes.txt"
    order="reserved shared"
    if [[ $pair == third ]]; then order="shared reserved"; fi
    for queue in $order; do
        name=fifo-1-$queue
        cp "$out/$name.$image_ext" "$folder/$name.$image_ext"
        python3 tests/mixed.py "$folder" "$name"
    done
    python3 tests/summarize.py "$folder" | tee "$folder/summary.txt"
done
