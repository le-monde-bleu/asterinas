#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail

if [ "$#" -ne 6 ]; then
    echo "usage: $0 SEBS_CPP_DIR IGRAPH_TARBALL RAPIDJSON_TARBALL MUSL_CC MUSL_CXX NEW_OUTPUT" >&2
    exit 2
fi

port=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
sebs=$(realpath -e -- "$1")
igraph=$(realpath -e -- "$2")
rapidjson=$(realpath -e -- "$3")
cc=$(command -v -- "$4")
cxx=$(command -v -- "$5")

sha256sum --check <<EOF
3b15eab6e3a6fdfd1783e8217d7cbaf5d3d366099e4e09d7bdc383e9a84c365e  $sebs/main.cpp
40b0300caf528e91b1a68fc698089f6a2919a8800285b041e6deb10fee6ccf01  $sebs/utils.hpp
03ba01db0544c4e32e51ab66f2356a034394533f61b4e16d769b9bbf5ad5e52c  $igraph
bf7ced29704a1e696fbccf2a2b4ea068e7774fa37f6d7dd4039d0787f8bed98e  $rapidjson
EOF

for compiler in "$cc" "$cxx"; do
    case "$("$compiler" -dumpmachine)" in
        x86_64-*-linux-musl) ;;
        *) echo "expected an x86-64 Linux musl compiler: $compiler" >&2; exit 2 ;;
    esac
done

mkdir -- "$6"
output=$(realpath -e -- "$6")
tar -xf "$igraph" -C "$output"
tar -xf "$rapidjson" -C "$output"

# f2c's arithmetic probe is an x86-64 musl executable and runs on this host.
cmake -S "$output/igraph-0.10.15" -B "$output/igraph-build" -GNinja \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_SYSTEM_NAME=Linux -DCMAKE_SYSTEM_PROCESSOR=x86_64 \
    -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DCMAKE_CROSSCOMPILING_EMULATOR=/usr/bin/env \
    -DCMAKE_C_COMPILER="$cc" -DCMAKE_CXX_COMPILER="$cxx" \
    -DCMAKE_INSTALL_PREFIX="$output/igraph" -DCMAKE_INSTALL_LIBDIR=lib \
    -DBUILD_SHARED_LIBS=OFF -DBUILD_TESTING=OFF -DIGRAPH_OPENMP_SUPPORT=OFF \
    -DIGRAPH_GLPK_SUPPORT=OFF -DIGRAPH_USE_INTERNAL_GMP=ON \
    -DIGRAPH_USE_INTERNAL_ARPACK=ON -DIGRAPH_USE_INTERNAL_BLAS=ON \
    -DIGRAPH_USE_INTERNAL_LAPACK=ON >"$output/igraph-configure.log" 2>&1
cmake --build "$output/igraph-build" --target install --parallel "${JOBS:-4}" \
    >"$output/igraph-build.log" 2>&1

# RapidJSON 1.1.0 declares an unused assignment to a const member.
"$cxx" -std=c++14 -Wno-template-body -O2 -static -no-pie -pthread \
    -I"$sebs" -isystem "$output/rapidjson-1.1.0/include" -isystem "$output/igraph/include/igraph" \
    "$sebs/main.cpp" "$port/graph.cpp" "$output/igraph/lib/libigraph.a" -o "$output/graph-bfs.elf" \
    >"$output/link.log" 2>&1
readelf -hW -lW "$output/graph-bfs.elf" >"$output/elf.txt"
if grep -Eq '^[[:space:]]+(INTERP|DYNAMIC)[[:space:]]' "$output/elf.txt"; then
    echo "graph-bfs.elf was linked with a dynamic loader" >&2
    exit 1
fi
(cd "$output" && sha256sum graph-bfs.elf) >"$output/sha256.txt"
