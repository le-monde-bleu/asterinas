#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
set -euo pipefail
tool="$(realpath "$(dirname "$0")/../tools/iot-build")"
case "$1" in temperature|industrial-gateway) name="$1";; *) exit 2;; esac
case "$2" in public|product-public) suite="$2";; *) exit 2;; esac
rec="$PWD/records/$suite/$name"
client=$(mktemp -d)
mkdir -p "$rec"
cp "$(dirname "$0")/m2_public.py" "$client"
cd "$client"
python3 -B "$tool" new "$name" --example "$name"
(cd "$name" && cargo check --workspace --locked --offline)
cfg="$name/system.toml"
if [[ $suite == product-public ]]; then
    cp "$name/product.toml" "$cfg"
fi
python3 -B "$tool" check "$cfg" >"$rec/check.txt"
python3 -B "$tool" graph "$cfg" >"$rec/graph.txt"
python3 -B "$tool" build "$cfg" >build.log
exportdir=$(tail -1 build.log)
cp "$exportdir"/{size.json,clients.json,extensions.json,inputs.json} "$rec/"
cp "$exportdir"/target/profiles/*/{plan.json,recipe.rs} "$rec/"
cp "$cfg" "$name/app.toml" "$rec/"
if [[ $suite == product-public ]]; then
    cp "$exportdir"/{bindings.json,closure.json} "$rec/"
fi
python3 -B m2_public.py "$name" "$exportdir" "$rec"
echo SUCCESS
