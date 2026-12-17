# Redis on Asterinas LibOS

For the static musl ELF server and `redis-benchmark`, see the
[native ELF profiles](../static-services.md). The WASI profile below also
supports the separate RDB experiments.

This x86_64 QEMU port runs Redis 8.8.0 as a WASI Preview 1 module.
Wasmi runs inside the native LibOS guest. The guest adapts TCP sockets,
readiness notifications, Redis's notification pipe, and Lua error recovery
to the services used by this profile.

The profile uses foreground IPv4 TCP at `10.0.2.15:6379`, one I/O thread,
and a limit of 128 clients. It disables RDB automatic saves and AOF.
The host forwards connections on loopback. Keep this development image on
an isolated network because it runs with protected mode disabled and without
authentication. The guest uses a synthetic wall clock and a boot-relative
monotonic clock backed by the architectural counter. Redis TIME and absolute
expiry use that synthetic epoch. The WASI adapter is specific to this Redis profile.

## Build from source and boot

Use the Asterinas development container with OVMF, QEMU, Bash, Python 3,
GNU Make, curl, and the x86_64 Linux build of WASI SDK 27.0. KVM also
requires `/dev/kvm`.
Run these commands from the repository root. The output directory must be
new and may be outside the checkout. Use paths without whitespace for the
checkout, SDK, and output because the upstream Makefiles expand tool commands.

```sh
cargo build --locked --manifest-path osdk/Cargo.toml -p cargo-osdk
export PATH="$PWD/osdk/target/debug:$PATH"
export WASI_SDK_PATH=/path/to/wasi-sdk-27.0-x86_64-linux
out="$(mktemp -d)/redis"
bash kernel/libos/ports/redis/build.sh "$out"
python3 kernel/libos/ports/redis/check-server-guest.py "$out"
```

Set `REDIS_SOURCE_ARCHIVE` to a previously downloaded archive to reuse it.
The builder checks the same SHA-256 with either input path. Set `OVMF_PATH`
if the firmware is outside the development container's default location.

The build produces `server-bundle/aster-libos-redis-osdk-bin.iso` and a
target-specific dependency list in `server-guest-deps.txt`. The smoke test
checks the first connection after boot, PING/SET/GET, cross-client reads,
reconnect, effective configuration, and Lua error recovery. It stores
serial output and the effective configuration alongside the bundle.
Pass `--check-clock` to verify its clock rate and relative key expiry.
Pass `--measure` to the smoke test to also run the stage 44 throughput
workload. The workload client in `kernel/libos/redis_workload_test.py` can
also target a running Redis server on the Linux ABI path.

## Load an existing RDB snapshot

Build with `build.sh OUTPUT_DIR --rdb` to enable the read-only startup
profile. Attach an ext2 volume as the first VirtIO block device (`vda`).
Place the snapshot at `/dump.rdb` on that volume. Wait for Redis to report
readiness before checking the imported keys. An empty volume starts with
an empty database. Use snapshots containing keys without absolute expiry.
Redis evaluates stored expiry timestamps against the profile's synthetic
wall clock, which starts at the same epoch on each boot.

For a fresh test volume and an RDB file produced by Redis 8.8.0:

```sh
disk="$(mktemp --suffix=.ext2)"
truncate -s 16M "$disk"
mke2fs -q -F -t ext2 -b 4096 -m 0 -O none,filetype "$disk"
debugfs -w -R "write dump.rdb /dump.rdb" "$disk"
e2fsck -fn "$disk"
```

Add these arguments to the QEMU invocation for the resulting boot image:

```sh
-drive file="$disk",format=raw,if=none,id=rdb,readonly=on \
-device virtio-blk-pci,drive=rdb,disable-legacy=on
```

Use `DBSIZE` and `GET` to check the keys from the host. This profile
provides startup recovery via the attached volume.

To enable manual snapshots, build with `--rdb-save` and attach a writable ext2 volume.
Run the following with `out` set to the build output and `disk` set to a test volume.

```sh
qemu-system-x86_64 -machine q35,accel=kvm -cpu host -m 1G -smp 1 \
  -bios "${OVMF_PATH:-/root/ovmf/release/OVMF.fd}" -display none -serial stdio \
  -monitor none -no-reboot -boot d -cdrom "$out/server-bundle/aster-libos-redis-osdk-bin.iso" \
  -drive file="$disk",format=raw,if=none,id=rdb,cache=directsync \
  -device virtio-blk-pci,drive=rdb,disable-legacy=on \
  -netdev user,id=net0,hostfwd=tcp:127.0.0.1:16379-:6379 \
  -device virtio-net-pci,netdev=net0,disable-legacy=on
```

From the host, run `redis-cli -p 16379 SET example persisted` and
`redis-cli -p 16379 SAVE`.
A successful reply follows synchronization of the temporary file, replacement
of `dump.rdb`, and synchronization of the directory.
Restart QEMU with the same volume and run `redis-cli -p 16379 GET example`.
The foreground profile keeps automatic RDB scheduling and AOF disabled.

To verify replacement and cold restart automatically, run:

```sh
out="$(mktemp -d)/redis"
bash kernel/libos/ports/redis/build.sh "$out" --rdb-save
python3 kernel/libos/ports/redis/check-rdb-roundtrip.py "$out" "$out/roundtrip"
```

The test creates a fresh ext2 volume, saves two versions, then writes an
unsaved key before stopping the VM.
A second boot checks the last saved version and the absence of the unsaved key.

## Validate under QEMU TCG

For the x86_64 q35/OVMF profile, pass `--tcg` to both commands. The build
adds `libos.clock=q35-acpi-pm` so LibOS calibrates its TSC against the q35
ACPI power-management timer at startup. Use default QEMU virtual time for
this profile. The host-side throughput measurement uses KVM vCPU accounting.

```sh
out="$(mktemp -d)/redis-tcg"
bash kernel/libos/ports/redis/build.sh "$out" --tcg
python3 kernel/libos/ports/redis/check-server-guest.py "$out" --tcg --check-clock
```

The picoserve regression can exercise the same calibration with both
network polling modes.

```sh
python3 kernel/libos/smoke_test.py --picoserve-only --compare-network-polling --tcg-clock
```

The build downloads Redis sources under Redis's upstream license choices.
Refer to the license files in the checksum-verified source archive.
