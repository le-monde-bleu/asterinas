#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_NET_OFFLINE=true
for arch in x86_64 aarch64 riscv64; do
    IOT_ARCH=$arch python3 -B audit.py
done
python3 -B tests/m1.py
python3 -B tests/boundary.py
python3 -B tests/config.py
python3 -B tests/combinations.py
python3 -B tests/external.py host
python3 -B developer/p13/gates.py tools/iot-build
echo 'PASS M1 HOST'
