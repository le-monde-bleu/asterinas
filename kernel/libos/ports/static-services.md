# Redis, NGINX and SQLite as static x86-64 ELFs

Each image runs one static musl executable in user mode. The shared runner
in `memcached/guest` provides a limited syscall interface on OSTD. The
existing Wasmi ports are separate builds. These examples require the
development container, KVM, OVMF, GNU binutils and the x86-64 musl compiler
and binutils on PATH. Build OSDK from this checkout as in the LibOS README.
Use a checkout path without an intermediate directory named `src` because
the component registry splits source paths at the first `src/`.

## Build from the repository root

Use the Redis 8.8.0 and NGINX 1.30.4 release archives. The builder verifies
their SHA-256 digests and selects only the static xxHash library for Redis.
Use the SQLite 3.48.0 amalgamation and the matching upstream
[`test/speedtest1.c`](https://github.com/sqlite/sqlite/blob/version-3.48.0/test/speedtest1.c).
Set `sources` to the directory containing these inputs.

```bash
ports=kernel/libos/ports
out=$(mktemp -d)
export OSDK_LOCAL_DEV=1
export PATH="$PWD/osdk/target/debug:$PATH"
for app in redis nginx; do
    version=8.8.0
    if [[ $app == nginx ]]; then version=1.30.4; fi
    bash "$ports/build-static-service.sh" "$app" "$sources/$app-$version.tar.gz" "$out/$app"
    bash "$ports/memcached/build-image.sh" "--$app" "$out/$app/$app.elf" "$out/$app-image"
done
bash "$ports/sqlite/build-speedtest-linux.sh" x86_64-unknown-linux-musl-gcc \
    "$sources/sqlite-amalgamation-3480000" "$sources/speedtest1.c" "$out/sqlite"
bash "$ports/memcached/build-image.sh" --sqlite-speedtest \
    "$out/sqlite/sqlite-speedtest1.elf" "$out/sqlite-speedtest-image"
```

## Boot and verify

Use an isolated development guest. Redis disables protected mode and has
no authentication, automatic saves or AOF. Keep forwarding on loopback.
The example starts one guest at a time. Wait for the Redis ready line or
the NGINX startup notices before running the client in another terminal.
Stop each server with Ctrl+C after testing. The SQLite guest exits through
the QEMU debug-exit device (host status 33 on success).

```bash
run_elf() {
    local app=$1
    local net=(-nic none)
    if [[ $app != sqlite-speedtest ]]; then
        local port=6379
        if [[ $app == nginx ]]; then port=8080; fi
        net=(-netdev "user,id=net0,hostfwd=tcp:127.0.0.1:2$port-:$port"
             -device virtio-net-pci,netdev=net0,disable-legacy=on,iommu_platform=on,ats=on)
    fi
    qemu-system-x86_64 -machine q35,accel=kvm,kernel-irqchip=split,max-ram-below-4g=512M \
        -cpu host -smp 2 -m 1024 -bios /root/ovmf/release/OVMF.fd \
        -display none -monitor none -serial stdio -no-reboot \
        -device intel-iommu,intremap=on,device-iotlb=on \
        -device isa-debug-exit,iobase=0xf4,iosize=0x04 "${net[@]}" \
        -cdrom "$out/$app-image/image/aster-libos-$app-osdk-bin.iso"
}
run_elf redis
run_elf nginx
run_elf sqlite-speedtest | tee "$out/sqlite.log"
```

Run the corresponding check from the repository root. Use the same
`out` directory for the SQLite log.

```bash
check=kernel/libos/ports/check-static-service.py
python3 "$check" redis --port 26379 -n 1000 -c 10
python3 "$check" nginx --port 28080 -n 1000 -c 10
python3 "$check" sqlite --log "$out/sqlite.log"
```

* Redis runs in standalone mode with up to 128 clients. The client checks
  a SET/GET/DEL round trip and runs [redis-benchmark](https://redis.io/docs/latest/operate/oss_and_stack/management/optimization/benchmarks/)
  for SET and GET. The request count applies to each command.
* NGINX uses a single foreground process, select and a RAMFS document root.
  The check verifies every byte of a 32 KiB response before running
  [ApacheBench](https://httpd.apache.org/docs/2.4/programs/ab.html) without keep-alive.
* SQLite uses RAMFS, scale 1, 65536 cache pages, 4096-byte pages and DELETE
  journaling. The check compares the verification hash with a Linux run of
  the same executable. This exercises the [SQLite CPU workload](https://sqlite.org/cpu.html).
  Guest elapsed times do not measure Cachegrind instruction counts.
  Use the existing `--sqlite-ext2` profile for the separate disk probes.
