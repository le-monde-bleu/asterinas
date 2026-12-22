#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run after the main measurements, without parallel builds.
set -euo pipefail
export M7_ROOT=$PWD/frozen
unset IOT_ARM_ICOUNT
mkdir "$2/repeat"
# Use the original media directly and keep the second series separate.
ln -s "$(realpath "$1/m7")" "$2/repeat/m7"
trap 'unlink "$2/repeat/m7"' EXIT
python3 -B kit/perf.py "$2/repeat" x86_64 >"$2/repeat/perf.log" 2>&1
python3 -B "$(dirname "$0")/../analysis/tails.py" "$2" "${@:3}"
