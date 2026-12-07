# iperf3 on native Asterinas LibOS

This port runs the upstream iperf3 3.20 static x86-64 musl ELF in an
OSTD user task. It shares the static ELF runtime with the Memcached port.
The guest runs `iperf3 -s -B 10.0.2.15 --one-off --forceflush`. The
port is exercised by the repository's TCP receive, UDP receive, and
reverse UDP transmit cases.

## Build

Use the Asterinas development container with the repository toolchain and
`cargo-osdk`. Supply the [iperf3 3.20 source archive] and an x86-64 musl
compiler. Both output directories must be new.

```sh
port=kernel/libos/ports/iperf3
bash "$port/build-static.sh" iperf-3.20.tar.gz "$MUSL_CC" /tmp/iperf3-static
bash "$port/build-image.sh" /tmp/iperf3-static/iperf3.elf /tmp/iperf3-native
```

The image is
`/tmp/iperf3-native/image/aster-libos-iperf3-osdk-bin.iso`.
The build also writes the target dependency report to
`/tmp/iperf3-native/guest-deps.txt` and checks that the graph excludes
`aster-core`.

## Run the three network benchmarks

Run the checks in the development container with iperf3 3.20 and
QEMU/KVM installed. The script boots the same ISO in an isolated TAP
network for each case. It saves both endpoints' statistics, guest
serial output, commands, and the image digest.

```sh
bash kernel/libos/ports/iperf3/check-native.sh \
    /tmp/iperf3-native/image/aster-libos-iperf3-osdk-bin.iso \
    "$(command -v iperf3)" /root/ovmf/release/OVMF.fd /tmp/iperf3-results
```

## Run TCP receive manually

In the development container, enter an isolated network namespace with
`unshare --net bash`. Run these commands in that shell with iperf3 3.20
and QEMU/KVM installed.

```sh
ip link set lo up
ip tuntap add dev astip0 mode tap
ip addr add 10.0.2.2/24 dev astip0
ip link set astip0 up
qemu-system-x86_64 -machine q35,accel=kvm -cpu host -m 1024 -smp 1 \
    -bios /root/ovmf/release/OVMF.fd \
    -cdrom /tmp/iperf3-native/image/aster-libos-iperf3-osdk-bin.iso \
    -display none -serial file:iperf3-serial.log -monitor none -no-reboot \
    -device isa-debug-exit,iobase=0xf4,iosize=0x04 \
    -netdev tap,id=eth0,ifname=astip0,script=no,downscript=no \
    -device virtio-net-pci,netdev=eth0,disable-legacy=on &
guest_pid=$!
trap 'kill "$guest_pid" 2>/dev/null || true' EXIT
until grep -q 'Server listening on 5201' iperf3-serial.log 2>/dev/null; do
    kill -0 "$guest_pid" || exit 1
    sleep 1
done
iperf3 -c 10.0.2.15 -J --get-server-output >iperf3-tcp.json
guest_exit=0
wait "$guest_pid" || guest_exit=$?
test "$guest_exit" -eq 33
trap - EXIT
```

The client JSON contains the receiver bandwidth and both endpoints'
transfer totals. The guest needs x86 RDRAND for the default iperf3
payload initialization through `/dev/urandom`.

[iperf3 3.20 source archive]: https://downloads.es.net/pub/iperf/iperf-3.20.tar.gz
