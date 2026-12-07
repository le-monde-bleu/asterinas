#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail

if [ "$#" -ne 6 ]; then
    echo "usage: $0 SEBS_CPP_DIR JPEG_TARBALL OPENCV_TARBALL MUSL_CC MUSL_CXX NEW_OUTPUT_DIR" >&2
    exit 2
fi

port=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
sebs=$(realpath -e -- "$1")
jpeg=$(realpath -e -- "$2")
opencv=$(realpath -e -- "$3")
cc=$(command -v -- "$4")
cxx=$(command -v -- "$5")

sha256sum --check <<EOF
dfcd605bfe4aec915560c33db7ae3ceaf2f99c5c97349019d036a45a832b4421  $sebs/function.hpp
5b9bbca2b2a87c6632c821799438d358e27004ab528abf798533c15d50b39f82  $jpeg
dde4bf8d6639a5d3fe34d5515eab4a15669ded609a1d622350c7ff20dace1907  $opencv
EOF

for compiler in "$cc" "$cxx"; do
    case "$("$compiler" -dumpmachine)" in
        x86_64-*-linux-musl) ;;
        *) echo "expected an x86-64 Linux musl compiler: $compiler" >&2; exit 2 ;;
    esac
done

mkdir -- "$6"
output=$(realpath -e -- "$6")
mkdir "$output/sebs"
patch -s -o "$output/sebs/function.hpp" "$sebs/function.hpp" "$port/check-decode.patch"
tar -xf "$jpeg" -C "$output"
tar -xf "$opencv" -C "$output"

cmake_flags=(
    -GNinja -DCMAKE_BUILD_TYPE=Release -DCMAKE_SYSTEM_NAME=Linux -DCMAKE_SYSTEM_PROCESSOR=x86_64
    -DCMAKE_C_COMPILER="$cc" -DCMAKE_CXX_COMPILER="$cxx"
    -DCMAKE_POLICY_VERSION_MINIMUM=3.5
)
jobs=${JOBS:-4}

cmake -S "$output/libjpeg-turbo-3.0.1" -B "$output/jpeg-build" "${cmake_flags[@]}" \
    -DCMAKE_INSTALL_PREFIX="$output/jpeg" -DCMAKE_INSTALL_LIBDIR="$output/jpeg/lib" \
    -DENABLE_SHARED=OFF -DENABLE_STATIC=ON -DWITH_TURBOJPEG=ON \
    >"$output/jpeg-configure.log" 2>&1
cmake --build "$output/jpeg-build" --target install --parallel "$jobs" \
    >"$output/jpeg-build.log" 2>&1

cmake -S "$output/opencv-4.5.0" -B "$output/opencv-build" "${cmake_flags[@]}" \
    -DCMAKE_INSTALL_PREFIX="$output/opencv" -DCMAKE_INSTALL_LIBDIR=lib \
    -DCMAKE_CXX_STANDARD=14 -DCMAKE_CXX_FLAGS="-include limits" \
    -DBUILD_LIST=core,imgproc,imgcodecs -DBUILD_SHARED_LIBS=OFF -DBUILD_ZLIB=ON \
    -DBUILD_TESTS=OFF -DBUILD_PERF_TESTS=OFF -DBUILD_EXAMPLES=OFF -DBUILD_opencv_apps=OFF \
    -DWITH_JPEG=ON -DBUILD_JPEG=OFF -DJPEG_INCLUDE_DIR="$output/jpeg/include" \
    -DJPEG_LIBRARY="$output/jpeg/lib/libjpeg.a" \
    -DWITH_PNG=OFF -DWITH_TIFF=OFF -DWITH_WEBP=OFF -DWITH_OPENEXR=OFF \
    -DWITH_JASPER=OFF -DWITH_OPENJPEG=OFF -DWITH_GDAL=OFF -DWITH_GDCM=OFF \
    -DWITH_IPP=OFF -DWITH_ITT=OFF -DWITH_OPENCL=OFF -DWITH_TBB=OFF \
    -DWITH_EIGEN=OFF -DWITH_LAPACK=OFF -DWITH_ADE=OFF \
    -DCPU_BASELINE=SSE3 -DCPU_DISPATCH= \
    >"$output/opencv-configure.log" 2>&1
cmake --build "$output/opencv-build" --target install --parallel "$jobs" \
    >"$output/opencv-build.log" 2>&1

"$cxx" -std=c++14 -O2 -static -no-pie -pthread \
    -I"$output/sebs" -I"$output/jpeg/include" -I"$output/opencv/include/opencv4" \
    "$port/thumbnail.cpp" -o "$output/thumbnail.elf" \
    "$output/opencv/lib/libopencv_imgcodecs.a" "$output/opencv/lib/libopencv_imgproc.a" \
    "$output/opencv/lib/libopencv_core.a" "$output/opencv/lib/opencv4/3rdparty/libzlib.a" \
    "$output/jpeg/lib/libturbojpeg.a" "$output/jpeg/lib/libjpeg.a" \
    -ldl -lrt >"$output/link.log" 2>&1

readelf -hW -lW "$output/thumbnail.elf" >"$output/elf.txt"
if grep -Eq '^[[:space:]]+(INTERP|DYNAMIC)[[:space:]]' "$output/elf.txt"; then
    echo "thumbnail.elf was linked with a dynamic loader" >&2
    exit 1
fi
(cd "$output" && sha256sum thumbnail.elf) >"$output/sha256.txt"
