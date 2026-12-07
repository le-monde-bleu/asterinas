#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail

port=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
if [ "${1:-}" = --http ]; then
    shift
    exec bash "$port/../memcached/build-image.sh" --graph-bfs-http "$@"
fi
exec bash "$port/../memcached/build-image.sh" --graph-bfs "$@"
