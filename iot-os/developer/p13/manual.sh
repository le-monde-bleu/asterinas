#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# In a fresh sibling extracted from dec847edd (iot-os/).
set -euo pipefail
export IOT_ARCH=$1 OSDK_LOCAL_DEV=1 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 OSTD_TASK_STACK_SIZE_IN_PAGES=128
source ./platform.sh
test ! -d target
mkdir -p report target/osdk/aster-iot-run-base
cp "$2" target/osdk/aster-iot-run-base/Cargo.lock
python3 -B tests/layout.py >report/layout.txt
for mode in cold cached;do
    date -u
    cat /proc/loadavg
    start=$(date +%s%N)
    # This target is fresh and both timed builds use identical inputs.
    cargo osdk build "${target_args[@]}" --features gateway,levels,heap-slab,best-fit,heap-check
    echo "$mode $(($(date +%s%N)-start))" >> report/build-ns.txt
    cmp "$2" target/osdk/aster-iot-run-base/Cargo.lock
    test -s "$boot_file"
    if [[ $mode == cached && ! -f $bin ]]; then continue; fi
    size "$bin" | tail -1 | awk '{print $1,$2,$3}' >>report/size.txt
    nm "$bin" | grep -E ' iot_(image|heap|limit|stacks)$' >>report/size.txt
done
python3 audit.py --boot >report/audit.txt
cp "$boot_file" "report/priority-gateway.$image_ext"
