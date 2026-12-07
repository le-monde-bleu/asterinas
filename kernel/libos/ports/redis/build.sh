#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
set -euo pipefail

port=$(cd -- "$(dirname -- "$0")" && pwd)
repo=$(cd -- "$port/../../../.." && pwd)
if (( $# < 1 || $# > 3 )); then
    echo "Usage: WASI_SDK_PATH=/path/to/wasi-sdk-27.0 bash $0 NEW_OUTPUT_DIR [--tcg] [--rdb|--rdb-save]" >&2
    exit 2
fi
output=$1
shift
boot_args=(--kcmd-args=loglevel=warn)
build_features=()
for option in "$@"; do
    case "$option" in
        --tcg) boot_args+=(--kcmd-args=libos.clock=q35-acpi-pm) ;;
        --rdb) build_features=(--features rdb) ;;
        --rdb-save) build_features=(--features rdb-save) ;;
        *) echo "Unknown option: $option" >&2; exit 2 ;;
    esac
done
sdk=$(realpath "${WASI_SDK_PATH:?Set WASI_SDK_PATH to WASI SDK 27.0}")
"$sdk/bin/clang" --version | grep -F wasi-sdk-27
mkdir -- "$output"
work=$(realpath "$output")
archive="$work/redis.tar.gz"
if [[ -n ${REDIS_SOURCE_ARCHIVE:-} ]]; then
    cp -- "$REDIS_SOURCE_ARCHIVE" "$archive"
else
    curl -fL --retry 2 https://codeload.github.com/redis/redis/tar.gz/refs/tags/8.8.0 -o "$archive"
fi
printf '%s  %s\n' 19736ce6117d90b3df032504c6e5c1ce41667ae47f073281b40d2f274c200a74 "$archive" | sha256sum -c -
tar -xf "$archive" -C "$work"

root="$work/stage43"
mkdir -p "$root/sdk" "$root/port" "$work/stage42"
mv "$work/redis-8.8.0" "$root/foreground-source"
ln -s "$sdk" "$root/sdk/wasi-sdk-27.0-x86_64-linux"
ln -s "$port/compat" "$work/stage42/compat"
ln -s "$port/compat" "$root/include"
cp "$port/"*.h "$root/"
cp "$port/"*.sh "$port/"*.c "$root/port/"
cp -r "$port/server-guest" "$root/port/"
src="$root/foreground-source"
python3 - "$root/port/server-guest/Cargo.toml" "$repo" <<'PY'
import json
import pathlib
import sys

manifest = pathlib.Path(sys.argv[1])
repo = pathlib.Path(sys.argv[2])
text = manifest.read_text()
for relative in ("kernel/libos", "ostd"):
    text = text.replace(f'"@ASTERINAS@/{relative}"', json.dumps(str(repo / relative)))
manifest.write_text(text)
PY
for patch in prepare-foreground-bio prepare-foreground-wasi prepare-wasi-no-signals prepare-wasi-debug; do
    python3 "$port/$patch.py" "$src"
done
(
    cd "$src/src"
    SOURCE_DATE_EPOCH=0 sh ./mkreleasehdr.sh
)
bash "$port/inventory-wasi-profile.sh" "$work"
bash "$port/compile-wasi-foreground-process.sh" "$work"
bash "$port/compile-wasi-debug.sh" "$work"
"$sdk/bin/clang" --target=wasm32-wasip1 -O2 -std=gnu11 -I"$port/compat" \
    -include "$port/wasi-inet-port.h" -c "$src/src/anet.c" -o "$root/full-anet.o"
cd "$root/port"
bash assemble-server-objects.sh
bash build-wasi-thirdparty.sh "$work"
bash build-hiredis.sh
bash link-server.sh
if [[ $(cat server-link.status) != 0 ]]; then
    cat server-link.log >&2
    exit 1
fi
cp redis-server.wasm server-guest/
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repo/target}"
export CARGO_INCREMENTAL=0
cd server-guest
cargo metadata --locked --format-version 1 >/dev/null
cargo osdk build --release --output "$work/server-bundle" "${build_features[@]}" "${boot_args[@]}"
cargo tree --manifest-path "$work/server-bundle/aster-libos-redis-run-base/Cargo.toml" \
    "${build_features[@]}" --target x86_64-unknown-none -e normal --prefix none >"$work/server-guest-deps.txt"
if grep -q '^aster-core ' "$work/server-guest-deps.txt"; then
    echo "The guest depends on aster-core" >&2
    exit 1
fi
