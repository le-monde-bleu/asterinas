#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run inside the Linux builder. Supply a fresh output path.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
sq=$(realpath "${1:?SQLite amalgamation directory}")
mkdir "${2:?fresh output directory}"
cd "$2"
cc=${CC:-x86_64-unknown-linux-musl-gcc}
python3 "$here/fixture.py" >pages.sha256
flags=(-O2 -I. -I"$sq")
"$cc" "${flags[@]}" -DSQLITE_THREADSAFE=0 -DSQLITE_TEMP_STORE=3 \
    -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_MAX_MMAP_SIZE=0 -c "$sq/sqlite3.c" -o sq.o
# The composite driver names the entry points independently of source names.
for spec in a:pilot d:cross p:identity f:fixed h:clock; do
    "$cc" "${flags[@]}" -DHIGH_BITS -Dmain=probe_${spec%:*} -c "$here/${spec#*:}.c" -o "${spec%:*}.o"
done
"$cc" "${flags[@]}" -Dmain=probe_b -c "$here/../../ports/sqlite/elf-probe.c" -o b.o
"$cc" -static -O2 "$here/suite.c" a.o d.o p.o b.o h.o f.o sq.o -Wl,--wrap=pread -lm -o N
"$cc" -static "${flags[@]}" -DTRACE_VFS "$here/fixed.c" sq.o -Wl,--wrap=pread -lm -o J
"$cc" -static -O2 -pthread -DINTERLEAVE "$here/identity.c" -o I
"$cc" -static -O2 -DHIGH_BITS "$here/clock.c" -o H
"$cc" -static -O2 -DUSER_EXCEPTION "$here/clock.c" -o U
sha256sum input.db N J I H U >payloads.sha256
