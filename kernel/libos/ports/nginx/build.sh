#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail
if [ "$#" -ne 3 ]; then
    echo "Usage: $0 NGINX_1_30_4_TARBALL WASI_SDK NEW_OUTPUT_DIR" >&2
    exit 2
fi

port_dir=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$port_dir/../../../.." && pwd)
archive=$(realpath -e -- "$1")
sdk=$(realpath -e -- "$2")
"$sdk/bin/clang" --version | grep -F wasi-sdk-27
mkdir -- "$3"
output=$(realpath -e -- "$3")
printf '%s  %s\n' 4261dc90e9e47c1c4041276e9aaa3d48ebe2e664f728e14fa95ae6c67d57a08b "$archive" |
    sha256sum -c -
tar -xf "$archive" -C "$output"
cd "$output/nginx-1.30.4"
python3 "$port_dir/prepare-foreground.py"
python3 "$port_dir/configure-wasi.py" "$PWD" "$sdk" >"$output/configure.log" 2>&1

platform_flags=(
    -include "$port_dir/wasi-platform.h"
    -D_WASI_EMULATED_MMAN -D_WASI_EMULATED_GETPID
)
source_paths=(-I src/core -I src/event -I src/event/modules -I src/event/quic -I src/os/unix -I objs)
link_wrap=--wrap=accept,--wrap=close,--wrap=fcntl,--wrap=recv,--wrap=send
link_wrap+=,--wrap=readv,--wrap=writev,--wrap=shutdown,--wrap=poll
"$sdk/bin/clang" -O2 -c -Wall -Wextra -Werror "$port_dir/wasi-network.c" -o objs/aster-network.o
"$sdk/bin/clang" -O2 -c -Wall -Wextra -Werror "${platform_flags[@]}" "${source_paths[@]}" \
    -D_WASI_EMULATED_SIGNAL -D_WASI_EMULATED_PROCESS_CLOCKS \
    "$port_dir/wasi-platform.c" -o objs/aster-platform.o

python3 - "$port_dir/wasi-platform.h" "$link_wrap" <<'PY'
from pathlib import Path
import shlex
import sys

header, wrap = sys.argv[1:]
makefile = Path("objs/Makefile")
text = makefile.read_text()
flags = "-include " + shlex.quote(header) + " -D_WASI_EMULATED_MMAN -D_WASI_EMULATED_GETPID"
before = " -D_WASI_EMULATED_PROCESS_CLOCKS"
if before not in text:
    raise SystemExit("generated NGINX compile flags changed")
text = text.replace(before, before + " " + flags)
text = text.replace("$(LINK) -o objs/nginx", "$(LINK) -Wl," + wrap
                    + " -o objs/nginx objs/aster-network.o objs/aster-platform.o")
text = text.replace("-lwasi-emulated-signal ", "-lwasi-emulated-mman -lwasi-emulated-getpid "
                    "-lwasi-emulated-signal ")
makefile.write_text(text)
PY
make -j "${NGINX_BUILD_JOBS:-4}" >"$output/wasm-build.log" 2>&1

guest="$output/guest"
mkdir -- "$guest"
cp -R "$port_dir/guest/src" "$guest/"
cp "$port_dir/guest/OSDK.toml" "$port_dir/guest/Cargo.lock" "$repo/rust-toolchain.toml" "$guest/"
python3 - "$port_dir/guest/Cargo.toml" "$repo" >"$guest/Cargo.toml" <<'PY'
from pathlib import Path
import sys

manifest, repository = sys.argv[1:]
print(Path(manifest).read_text().replace("@ASTERINAS@", repository), end="")
PY
cp objs/nginx "$guest/nginx.wasm"
python3 -c 'import sys; sys.stdout.buffer.write(bytes(range(256)) * 128)' >"$guest/index.html"

cd "$guest"
cargo tree --locked --target x86_64-unknown-none -e normal --prefix none >"$output/guest-deps.txt"
if grep -q '^aster-core ' "$output/guest-deps.txt"; then
    echo "The NGINX image cannot depend on aster-core" >&2
    exit 1
fi
cargo osdk build --release --output "$output/image" >"$output/image-build.log" 2>&1
printf '%s\n' "$output/image/aster-libos-nginx-osdk-bin.iso"
