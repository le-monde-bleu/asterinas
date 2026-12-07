#!/bin/bash
# SPDX-License-Identifier: MPL-2.0
set -eu
cd "$(dirname "$0")"
root=$(realpath ..)
sdk="$root/sdk/wasi-sdk-27.0-x86_64-linux"
deps="$root/wasi-deps"
lua="$deps/lua/src"
test -e "$deps/src" || ln -s "$root/foreground-source/src" "$deps/src"
python3 - "$lua/loslib.c" <<'PY'
from pathlib import Path
import sys
p=Path(sys.argv[1])
s=p.read_text()
mark="static int os_tmpname"
if "#ifndef __wasi__\n"+mark not in s:
    i=s.index(mark)
    j=s.index("\n}\n",i)+3
    s=s[:i]+"#ifndef __wasi__\n"+s[i:j]+"#endif\n"+s[j:]
    s=s.replace('  {"tmpname",   os_tmpname},', '#ifndef __wasi__\n  {"tmpname",   os_tmpname},\n#endif')
    p.write_text(s)
PY
make -C "$lua" -j4 a CC="$sdk/bin/clang --target=wasm32-wasip1" \
    AR="$sdk/bin/llvm-ar rc" RANLIB="$sdk/bin/llvm-ranlib" \
    MYCFLAGS="-I$root/foreground-source/deps/lua/src -ffunction-sections -fdata-sections -D_WASI_EMULATED_PROCESS_CLOCKS -D__wasm_exception_handling__ -mllvm -enable-emscripten-sjlj"
test -d "$deps/tre" || cp -r "$root/foreground-source/deps/tre" "$deps/tre"
chmod -R u+w "$deps/tre"
make -C "$deps/tre" -j4 libtre.a CC="$sdk/bin/clang --target=wasm32-wasip1" AR="$sdk/bin/llvm-ar"
"$sdk/bin/clang" --target=wasm32-wasip1 -O2 -c "$root/../stage42/compat/netdb.c" -o netdb.o
printf 'int __THREW__, __threwValue;\n' >sjlj-globals.c
printf '%s\n' invoke_vii emscripten_longjmp __wasm_setjmp __wasm_setjmp_test setTempRet0 getTempRet0 >sjlj-imports.txt
printf '%s\n' aster_redis_bind aster_redis_connect aster_redis_getpeername \
    aster_redis_getsockname aster_redis_listen aster_redis_pipe aster_redis_setsockopt \
    aster_redis_socket probe_accept probe_close probe_fcntl >>sjlj-imports.txt
status=0
"$sdk/bin/clang" --target=wasm32-wasip1 -Wl,--error-limit=0 -Wl,--export-table -Wl,--export=__stack_pointer -Wl,--export=__THREW__ -Wl,--export=__threwValue \
    -Wl,--allow-undefined-file=sjlj-imports.txt "$root/redis-server-combined.o" sjlj-globals.c foreground-os.c server-net.c \
    "$deps"/fpconv_dtoa.o "$deps"/xxhash.o "$deps"/hdr_histogram.o "$lua/liblua.a" "$deps/tre/libtre.a" hiredis/libhiredis.a netdb.o \
    -lwasi-emulated-signal -lwasi-emulated-process-clocks -lwasi-emulated-getpid -lm \
    -o redis-server.wasm >server-link.log 2>&1 || status=$?
printf '%s\n' "$status" >server-link.status
sed -n 's/.*undefined symbol: \(.*\)/\1/p' server-link.log | sort -u >server-unresolved.txt
