#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
set -euo pipefail

if [[ $# != 3 || ! $1 =~ ^(redis|nginx)$ ]]; then
    echo "usage: $0 redis|nginx SOURCE_TAR_GZ NEW_OUTPUT" >&2
    exit 2
fi
app=$1
source_archive=$(realpath -e -- "$2")
cc=${MUSL_CC:-x86_64-unknown-linux-musl-gcc}
case "$("$cc" -dumpmachine)" in
    x86_64-*-linux-musl) ;;
    *) echo "expected an x86-64 musl compiler" >&2; exit 2 ;;
esac
case "$app" in
    redis) digest=19736ce6117d90b3df032504c6e5c1ce41667ae47f073281b40d2f274c200a74 ;;
    nginx) digest=4261dc90e9e47c1c4041276e9aaa3d48ebe2e664f728e14fa95ae6c67d57a08b ;;
esac
printf '%s  %s\n' "$digest" "$source_archive" | sha256sum -c -
mkdir -- "$3"
cd -- "$3"
tar xzf "$source_archive"
if [[ $app == redis ]]; then
    # The musl toolchain cannot link xxHash's shared object with -static.
    sed -i 's/xxhash && $(MAKE) lib /xxhash \&\& $(MAKE) libxxhash.a /' redis-8.8.0/deps/Makefile
    grep -qF 'xxhash && $(MAKE) libxxhash.a ' redis-8.8.0/deps/Makefile
    make -C redis-8.8.0 -j"${JOBS:-8}" redis-server MALLOC=libc BUILD_TLS=no \
        OPTIMIZATION=-O2 LDFLAGS=-static CC="$cc" \
        AR=x86_64-unknown-linux-musl-ar RANLIB=x86_64-unknown-linux-musl-ranlib
    binary=redis-8.8.0/src/redis-server
else
    (
        cd nginx-1.30.4
        ./configure --with-cc="$cc" --with-ld-opt=-static --prefix=/ \
            --without-http_rewrite_module --without-http_gzip_module \
            --without-http-cache --without-http_auth_basic_module \
            --with-select_module --error-log-path=stderr
        make -j"${JOBS:-8}"
    )
    binary=nginx-1.30.4/objs/nginx
fi
strip -o "$app.elf" "$binary"
readelf -lW "$app.elf" >elf.txt
if grep -Eq '^[[:space:]]+(INTERP|DYNAMIC)[[:space:]]' elf.txt; then
    echo "expected a static ELF" >&2
    exit 1
fi
sha256sum "$app.elf" >sha256.txt
