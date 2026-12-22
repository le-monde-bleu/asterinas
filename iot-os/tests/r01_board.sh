#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run from an isolated OSDK build root with the same environment as M7.
set -euo pipefail
root=$(realpath "$(dirname "$0")")
arch=$1
case "$arch" in x86_64|aarch64|riscv64) ;; *) exit 2 ;; esac
python3 -B "$root/m4_board.py" "$arch" legacy-app fifo bitmap edf fifo-udp
python3 -B "$root/m5_board.py" "$arch" gateway-bits-pages service-binary-slabs joint-binary-slabs abort-bits-pages
python3 -B "$root/m6_board.py" "$arch" temp-event temp-workers udp-workers svc-dense-basic svc-sparse-scaled temp-batch
echo "PASS R1 $arch"
