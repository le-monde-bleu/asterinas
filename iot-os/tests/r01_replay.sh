#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
set -euo pipefail
exec python3 -B "$(dirname "$0")/../experiments/runners/history.py" r01 "$@"
