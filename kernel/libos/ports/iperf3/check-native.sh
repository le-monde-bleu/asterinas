#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail

if [ "$#" -ne 4 ]; then
    echo "usage: $0 ISO IPERF3_CLIENT OVMF NEW_RESULTS_DIR" >&2
    exit 2
fi

image=$(realpath -e "$1")
client=$(realpath -e "$2")
ovmf=$(realpath -e "$3")
mkdir -- "$4"
results=$(realpath -e "$4")
sha256sum "$image" "$client" "$ovmf" >"$results/sha256.txt"
"$client" --version >"$results/client-version.txt"
qemu-system-x86_64 --version >"$results/qemu-version.txt"

for mode in tcp udp-rx udp-tx; do
    mkdir "$results/$mode"
    (
        cd "$results/$mode"
        unshare --net bash -s -- "$image" "$client" "$ovmf" "$mode" <<'RUN'
set -euo pipefail
image=$1
client=$2
ovmf=$3
mode=$4
case "$mode" in
    tcp) args=() ;;
    udp-rx) args=(-u -b 0 -l 1460) ;;
    udp-tx) args=(-R -u -b 0 -l 1460) ;;
esac

ip link set lo up
ip tuntap add dev astip0 mode tap
ip addr add 10.0.2.2/24 dev astip0
ip link set astip0 up
qemu=(
    qemu-system-x86_64 -machine q35,accel=kvm -cpu host -m 1024 -smp 1
    -bios "$ovmf" -cdrom "$image" -display none -serial file:serial.log
    -monitor none -no-reboot -device isa-debug-exit,iobase=0xf4,iosize=0x04
    -netdev tap,id=eth0,ifname=astip0,script=no,downscript=none
    -device virtio-net-pci,netdev=eth0,disable-legacy=on
)
printf '%q ' "${qemu[@]}" >qemu.command
timeout 75 "${qemu[@]}" >qemu.log 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
for ((attempt=0; attempt<45; attempt++)); do
    if grep -q 'Server listening on 5201' serial.log 2>/dev/null; then break; fi
    kill -0 "$pid"
    sleep 1
done
grep -q 'Server listening on 5201' serial.log

printf '%q ' "$client" -c 10.0.2.15 -J --get-server-output "${args[@]}" >client.command
timeout 40 "$client" -c 10.0.2.15 -J --get-server-output "${args[@]}" >client.json 2>client.stderr
status=0
wait "$pid" || status=$?
trap - EXIT
printf '%s\n' "$status" >qemu.status
test "$status" -eq 33
! grep -aEq 'unsupported syscall|user task [0-9]+ stopped|panic' serial.log
python3 - "$mode" <<'PY'
import json
import sys

with open("client.json", encoding="utf-8") as source:
    result = json.load(source)
assert not result.get("error"), result.get("error")
assert result.get("server_output_text"), "missing server output"
end = result["end"]
for direction in ("sum_sent", "sum_received"):
    metrics = end[direction]
    assert metrics["bytes"] > 0 and 9.5 <= metrics["seconds"] <= 15, metrics
    print(sys.argv[1], direction, json.dumps(metrics))
PY
RUN
    )
done
