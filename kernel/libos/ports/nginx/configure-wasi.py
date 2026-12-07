#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Configure the NGINX 1.30.4 source tree for the foreground WASI port."""

import argparse
from pathlib import Path
import shlex
import subprocess


SIZE_PROBE = """_Static_assert(sizeof($ngx_type) == NGX_PROBE_SIZE, "size");
int main(void) { return 0; }
END

for candidate in 4 8; do
    if $CC $CC_TEST_FLAGS $CC_AUX_FLAGS -DNGX_PROBE_SIZE=$candidate \\
        -c $NGX_AUTOTEST.c -o $NGX_AUTOTEST.o >> $NGX_AUTOCONF_ERR 2>&1; then
        ngx_size=$candidate
        echo " $ngx_size bytes"
        break
    fi
done

"""


def prepare(source):
    if "#define nginx_version      1030004" not in (
        source / "src/core/nginx.h"
    ).read_text():
        raise ValueError("expected NGINX 1.30.4")

    compiler_check = source / "auto/cc/name"
    text = compiler_check.read_text()
    start = text.index('    ngx_feature="C compiler"')
    end = text.index("    . auto/feature", start)
    check = text[start:end].replace("ngx_feature_run=yes", "ngx_feature_run=no")
    compiler_check.write_text(text[:start] + check + text[end:])

    size_check = source / "auto/types/sizeof"
    text = size_check.read_text()
    start = text.index("int main(void)")
    if "NGX_PROBE_SIZE" in text:
        start = text.index("_Static_assert")
    end = text.index("case $ngx_size in", start)
    size_check.write_text(text[:start] + SIZE_PROBE + text[end:])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("wasi_sdk", type=Path)
    parser.add_argument("--compat", type=Path)
    args = parser.parse_args()
    source = args.source.resolve(strict=True)
    compiler = args.wasi_sdk.resolve(strict=True) / "bin/clang"
    if not compiler.is_file():
        parser.error(f"missing compiler {compiler}")

    compile_options = ["-D_WASI_EMULATED_SIGNAL", "-D_WASI_EMULATED_PROCESS_CLOCKS"]
    if args.compat is not None:
        compile_options.append("-I" + str(args.compat.resolve(strict=True)))

    prepare(source)
    subprocess.run(
        [
            "./configure",
            "--with-cc=" + shlex.quote(str(compiler)),
            "--crossbuild=WASI:wasm32",
            "--with-cc-opt=" + shlex.join(compile_options),
            "--with-ld-opt=-lwasi-emulated-signal -lwasi-emulated-process-clocks",
            "--without-pcre",
            "--without-http_rewrite_module",
            "--without-http_gzip_module",
            "--with-poll_module",
        ],
        cwd=source,
        check=True,
    )


if __name__ == "__main__":
    main()
