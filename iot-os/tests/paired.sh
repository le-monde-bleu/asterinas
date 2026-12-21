#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run in a fresh sibling of iot-os with P10 files and P11 platform.sh.
# Input arguments: P11 source tree, audited boot.lock, architecture.
set -euo pipefail
export IOT_ARCH=$3 IOT_ARM_ICOUNT=1 OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 PATH="$PWD/../osdk/target/debug:$PATH"
unset CARGO_TARGET_DIR
source ./platform.sh
mkdir -p target/seed
cp "$2" target/seed/boot.lock
lock=target/osdk/aster-iot-run-base/Cargo.lock
echo "phase features text data bss span" > target/paired.txt
for phase in p10 p11; do
    if [[ $phase == p11 ]]; then
        cp -r "$1"/{src,tools,tests,crates,Cargo.toml,acceptance.sh} .
        if [[ -d "$1/applications" ]]; then cp -r "$1/applications" .; fi
    fi
    for f in base mixed gateway,levels,ring,dense,heap-check,best-fit actuator,quantum3,dense,heap-check,thread-events; do
        stage=target/osdk/aster-iot-osdk-bin.elf
        if [[ -f $stage ]]; then unlink "$stage"; fi
        if [[ $phase == p10 ]]; then
            IOT_LEGACY=1 build_kernel --features "${f/base/}"
        else
            build_kernel --features "${f/base/}"
        fi
        cmp "$lock" target/seed/boot.lock
        span=$(nm "$bin" | awk '$3=="iot_image"{print $1}')
        size "$bin" | awk -v p="$phase" -v f="$f" -v s="$((16#$span))" 'NR==2{print p,f,$1,$2,$3,s}' >> target/paired.txt
    done
done
