# Memcached on Asterinas LibOS

This port runs a static build of upstream Memcached 1.6.42 in x86-64 user
mode. OSTD provides CPU contexts, shared mappings and tasks. The application
adapter joins TCP readiness with the notification pipes, event counters and
deadlines used by Memcached and libevent. Memcached accepts connections on
the listener thread and dispatches them to its upstream worker threads.

The profile serves an in-memory cache over IPv4 TCP at `10.0.2.15:11211`.
Use an isolated test network. The foreground process uses four cache workers,
the guest's monotonic clock and a synthetic wall-clock epoch. The Linux-style
syscall adapter covers the embedded musl application's exercised startup and
service paths. The build checks that the guest excludes `aster-core`.

## Build

Run inside the Asterinas development container with the repository toolchain
and `cargo-osdk`. Provide the official `memcached-1.6.42.tar.gz`, an x86-64
Linux musl compiler, and libevent 2.1.13 headers and static library. Set
`MUSL_CC`, `LIBEVENT_INCLUDE` and `LIBEVENT_LIB` to their paths. Both output
directories must be new.

```sh
port=kernel/libos/ports/memcached
bash "$port/build-static.sh" memcached-1.6.42.tar.gz "$MUSL_CC" \
    "$LIBEVENT_INCLUDE" "$LIBEVENT_LIB" /tmp/memcached-static
bash "$port/build-image.sh" /tmp/memcached-static/memcached.elf /tmp/memcached-image
```

The image is `/tmp/memcached-image/image/aster-libos-memcached-osdk-bin.iso`.
The build directory keeps the exact target dependency tree and OSDK log.

## Run and verify

Use QEMU/KVM and OVMF on x86-64 with 512 MiB and one vCPU. Start `unshare --net bash`
inside the development container, then run the following commands in that shell:

```sh
ip link set lo up
ip tuntap add dev astmc0 mode tap
ip address add 10.0.2.2/24 dev astmc0
ip link set astmc0 up
OVMF_PATH=/root/ovmf/release/OVMF.fd
qemu-system-x86_64 -machine q35,accel=kvm -cpu host -m 512 -smp 1 \
    -bios "$OVMF_PATH" -cdrom /tmp/memcached-image/image/aster-libos-memcached-osdk-bin.iso \
    -display none -serial file:/tmp/memcached-serial.log -monitor none \
    -netdev tap,id=eth0,ifname=astmc0,script=no,downscript=no \
    -device virtio-net-pci,netdev=eth0,disable-legacy=on &
guest_pid=$!
trap 'kill "$guest_pid" 2>/dev/null || true' EXIT
```

After boot, run the checker in the same shell. The benchmark command uses
`memaslap` from libmemcached 1.0.18 on `PATH`. The quick check uses Python alone.

```sh
python3 "$port/check-memcached.py" 10.0.2.15 /tmp/memcached-check --quick
python3 "$port/check-memcached.py" 10.0.2.15 /tmp/memcached-benchmark
```

The quick check covers cross-connection SET/GET, an overwrite, reconnect, a
cache miss and the upstream stats and version responses. The benchmark command runs the repository's three 30-second
cases and writes the client log and JSON result for each case. The `--case`
argument selects an individual case. Capture the guest serial log alongside
the client output to check for runtime failures.
