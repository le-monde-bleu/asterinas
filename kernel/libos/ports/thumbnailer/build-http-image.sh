#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail
port=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
exec bash "$port/../memcached/build-image.sh" --thumbnailer-http "$@"
