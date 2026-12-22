#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
set -euo pipefail
exec bash "$(dirname "$0")/../experiments/runners/m6.sh" "$@"
