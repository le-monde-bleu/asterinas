#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Use a separate clean build tree per architecture (OSDK stages a common ELF).
set -euo pipefail
cd "$(dirname "$0")"
export IOT_ARCH=${1:?usage: bash cross.sh x86_64, aarch64 or riscv64}
source ./platform.sh
bash check.sh target/pre
bash net.sh target/net target/pre
python3 tests/capture.py target/net
if [[ $IOT_ARCH != x86_64 ]]; then python3 tests/no_nic.py target/net; fi
bash mixed.sh target/matrix target/pre
bash mixed_extra.sh target/matrix target/pre
