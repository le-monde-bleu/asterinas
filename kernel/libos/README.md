# Asterinas LibOS

A LibOS application is a `no_std` crate linked with `aster-libos` and the OS
services it selects through Cargo features. It boots through `#[ostd::main]`.
The runtime initializes the selected components, runs the application in an
OSTD task, and powers off when the application returns its exit code.

The examples target single-vCPU x86_64 QEMU guests. The file-backed HTTP
profile takes a boot archive. The storage example takes a VirtIO disk image.

| Feature | Application API | Requirements |
| --- | --- | --- |
| `console` | `console::write` | UART, with `earlycon` in the VirtIO examples |
| `net` | `net::UdpIpv4` | VirtIO network with caller-driven polling by default |
| `background-net` | The same UDP and TCP APIs | Enables `net` and starts a polling task |
| `tcp` | `net::tcp::TcpIpv4Listener` | Enables `net` and uses the same polling loop |
| `files` | `files::BootFiles` | Trusted, uncompressed `newc` initramfs |
| `files-tree` | `files::ArchiveTree` | Includes `files` and resolves names through directories |
| `block` | `block::lookup_by_name`, block I/O through `VmIo` | VirtIO block device |
| `ramfs` | `files::ramfs::RamFs` | Volatile writable files, no disk |
| `ext2` | `ext2::Ext2::mount` | Requires a dedicated block volume ([format and API](#native-writable-ext2)) |
| `virtiofs` | `files::virtiofs::SharedRoot::from_tag` | Read-only regular files from a tagged VirtIO filesystem export |

See the [capability and contract catalog](CAPABILITIES.md) for shared providers,
Linux ABI choices and the out-of-tree assembly check.

## Static ELF services

See [Redis, NGINX and SQLite on the native ELF runner](ports/static-services.md)
for image builds, QEMU networking and benchmark checks.

## Run the examples

Use the Asterinas development container. Build OSDK from the repository root
in local development mode so the application and generated entry point share
the same OSTD.

```sh
OSDK_LOCAL_DEV=1 cargo build --locked --manifest-path osdk/Cargo.toml --bin cargo-osdk
export PATH="$PWD/osdk/target/debug:$PATH"
(cd kernel/libos/apps/hello && cargo osdk run)
```

The guest prints `Hello from Asterinas LibOS!` and exits successfully.

Run the network example in one terminal.

```sh
cd kernel/libos/apps/udp-echo
cargo osdk run
```

Once the guest prints `LibOS UDP echo ready`, run this check in a second
terminal on the QEMU host. QEMU forwards loopback UDP port 18080 to guest
port 8000. The client retries while the guest resolves the next hop.

```sh
python3 - <<'PY'
import socket

payload = b"asterinas-libos"
with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
    client.connect(("127.0.0.1", 18080))
    client.settimeout(0.25)
    for _ in range(12):
        client.send(payload)
        try:
            assert client.recv(2048) == payload
            print("UDP echo verified")
            break
        except TimeoutError:
            pass
    else:
        raise SystemExit("No UDP echo received")
PY
```

The guest exits after two seconds without a new datagram following its first
reply attempt.

By default, the UDP echo image compiles without TCP. To link the same
application with TCP enabled, run `cargo osdk run --features tcp` from the
UDP example directory.

The x86 examples use `run.boot.component_kcmd_args` to require `earlycon`
when both the UART and command-line components are selected. OSDK checks
the requirement before building the image and includes their dependency
paths in the missing-argument diagnostic.
The x86 VirtIO network configuration links the early
command-line parser, which uses `earlycon` to initialize the UART used by
the console service.

## Verify storage across two boots

From `kernel/libos/apps/storage`, create a dedicated scratch disk.
The write mode overwrites its first sector.

```sh
scratch=$(mktemp -d)
truncate -s 8M "$scratch/storage.img"
(
set -e
for mode in write verify; do
    cargo osdk run --kcmd-args="libos.storage=$mode" \
        --qemu-args="-drive id=storage,file=$scratch/storage.img,format=raw,cache=writeback,if=none" \
        --qemu-args="-device virtio-blk-pci,drive=storage,disable-legacy=on"
done
)
```

The first boot checks the disk boundary, writes a sector, and flushes the
device. The second boot compares the sector with the original payload. With
no `libos.storage` parameter the example only probes the device by reading
one sector.

## Serve HTTP from memory or a boot archive

Run these commands from `kernel/libos/apps/http` in the development container.
Start the memory-backed image with `cargo osdk run` and request it from another
terminal with `curl http://127.0.0.1:18081/index.html`.

To serve a file, pass an uncompressed `newc` archive with a regular file named
`index.html` at its root:

```sh
fixture=$(mktemp -d)
printf 'Asterinas LibOS archive response\n' > "$fixture/index.html"
(cd "$fixture" && printf 'index.html\n' | cpio -o -H newc > files.cpio)
cargo osdk run --features files --initramfs "$fixture/files.cpio"
```

The images share the TCP listener and request handler. The optional `files`
service indexes an archive supplied through OSTD at boot, copying each file
into memory and sharing one stored body per hard-linked inode. Use a dedicated
archive containing the regular files you want to serve.

Use `--features tree-files` to resolve paths through the same directory
tree used by the Linux ABI's read-only `bootarchive` mount. It rejects archive
paths with conflicting file and directory names, non-directory ancestors, or
a component longer than 255 bytes. Use `--features scan-files` to scan the
archive for each lookup. If both features are enabled, the example scans.

The memory-backed example also provides `/assets/about.txt` and `/empty.txt`.
All profiles return 404 for unknown paths and exit after a short idle period
once a response has been served. Add the `persistent` feature for a server
that keeps listening until the guest stops.

## Run the picoserve port

The independent Cargo workspace at `kernel/libos/ports/picoserve` runs the
upstream picoserve HTTP engine using LibOS TCP and the OSTD clock. From that
directory, run `cargo osdk run --features background-net` in the development
container, then request `http://127.0.0.1:18082/index.html`.

To relocate the port, copy its workspace and the repository's
`rust-toolchain.toml` to a directory outside Asterinas. Change the
`aster-libos` and `ostd` path dependencies in that copy of `Cargo.toml`
to the checkout's `kernel/libos` and `ostd` directories.

The port serves embedded files. The base configuration services one TCP
connection at a time. `concurrent-http` uses background network polling and
shares the listener among 20 workers, each with its own request buffer and
deadline. Enable `wait-metrics` for the single-connection policy comparison.

From the Asterinas checkout, run the port's regression checks:

```sh
python3 kernel/libos/smoke_test.py --picoserve-only --compare-network-polling
```

Run the single-vCPU QEMU comparison of application wait policies from the
repository root:

```sh
python3 kernel/libos/smoke_test.py --picoserve-wait-report wait-report.json
```

Both variants use background network polling. The report contains per-batch
future poll counts, host vCPU CPU time in clock ticks, response time after the
last request fragment in nanoseconds, and the unstripped ELF size in bytes.

### Serve host files through VirtIO-FS

Select `file-virtiofs` to read the fixed file routes from a host export
with the tag `aster-virtiofs`. Put `32768bytes.html` in the export for the
32 KiB route. The guest uses read-only file operations.

Use the following commands in the development container with KVM and
`virtiofsd` to test two exports against the same image:

```sh
work="$(mktemp -d)"
python3 kernel/libos/export_network_app.py http "$work/http"
(
  cd "$work/http"
  cargo osdk build --release --features file-virtiofs,background-net \
    --kcmd-args=earlycon --output "$work/image"
)
python3 kernel/libos/virtiofs_http_test.py \
  "$work/image/aster-libos-picoserve-osdk-bin.iso" "$work/test"
```

The test creates different 32 KiB files in two host directories, validates
both HTTP bodies and the image hash, and checks the empty-file and missing-file
responses. The report and the QEMU and virtiofsd logs stay in `"$work/test"`.

## Run the application acceptance checks

Use the development container, a matching OSDK on `PATH`, and access to KVM.
The HTTP check defaults to 10,000 requests with 20 concurrent clients, using
the port's concurrent configuration. It verifies the status and response body
of every request. Run the KVM acceptance workload on TAP in an isolated
network namespace. Inside the development container, run:

```sh
unshare --net sh -ec '
    ip link set lo up
    ip tuntap add dev libos-test mode tap
    ip addr add 10.0.2.2/24 dev libos-test
    ip link set libos-test up
    CARGO_NET_OFFLINE=true python3 kernel/libos/http_release_test.py \
        --network tap --report /tmp/libos-http.json
'
```

Build the port once with access to its Cargo dependencies before the isolated
run. The load uses a distinct source port for each connection. Reserve ports
20000–29999 or choose a free range outside the namespace's ephemeral ports
with `--source-port-start`. Use
`--network user` to exercise QEMU's loopback port forwarding.

The UDP check exercises manual and background polling and boots the network
image without its VirtIO device to check the diagnostic.

```sh
python3 kernel/libos/network_contract_test.py --report /tmp/libos-udp.json
```

Follow the [external deployment guide](DEPLOYMENT.md) for the RAMFS and ext2
storage applications, including the persistent readback after reboot.

## Compare VirtIO polling policies

The Linux VirtIO interface and the LibOS network runtime use
`aster-virtio-net-iface` for device lookup, Ethernet interface construction, and
registration of receive and send notifications.

The UDP echo benchmark compares background polling with polling from the
device callback. Each pass has the same receive budget. In the direct variant,
the background task still handles pending work and polling deadlines.

```sh
python3 kernel/libos/udp_poll_bench.py udp-poll-report.json
```

The optional `--baseline` runs manual and background polling. The report
records echo counts, p95 round-trip time, and host vCPU clock ticks for sparse
and burst workloads. The two instrumented policies also report device
notifications, callback and worker polls, and receive-budget exhaustion.

## Compare read-only archive backends

The HTTP application uses the shared `aster-readonly-files` backend with the
`files` feature. Use `scan-files` to read the same raw `newc` archive by
scanning it for each request.

The Linux ABI exposes the same raw boot archive as a root-readable snapshot
of regular files and directories. With `CAP_SYS_ADMIN`, mount it on a separate
directory using `mount -t bootarchive -o ro none /mnt/bootarchive`. Hard links
share inode identity within the mount. The mount requires an uncompressed
boot archive.

Run the two HTTP strategies and the Linux VFS smoke test on one archive:

```sh
MAKEFLAGS="CARGO_OSDK=$PWD/osdk/target/debug/cargo-osdk" \
    python3 kernel/libos/smoke_test.py --bootarchive-only
```

Measure lookup costs in the development container:

```sh
cargo run --locked --release -p aster-readonly-files --features archive \
    --example lookup_cost -- files.cpio 1000 index.html missing
```

The output records one-time index construction, cumulative lookup time, and the
copied payload bytes retained by the index. Payload bytes exclude allocator
overhead and the memory used by path and inode metadata.

## Run the smoke checks

From the repository root in the development container, run with the OSDK
binary built above:

```sh
MAKEFLAGS="CARGO_OSDK=$PWD/osdk/target/debug/cargo-osdk" python3 kernel/libos/smoke_test.py
```

The default run checks boot and exit status, UDP replies, and the HTTP status
and body from the native memory and archive profiles. It checks that the two
UDP builds differ in their TCP symbols and that archive symbols appear in the file-backed HTTP
build. It also runs the Linux ABI boot test with its initramfs. Use
`--libos-only` to run just the LibOS checks.

The UDP and HTTP examples use the same socket operations with absolute
deadlines in both polling modes. Their default mode polls from the caller.
Build either example with `--features background-net` to poll from a LibOS
task. Device interrupts and timer deadlines mark polling work pending. The
task stays runnable and observes that work when it resumes. A blocked caller
sleeps until network progress or its deadline.

Pass `--compare-network-polling` to the smoke script to run the same UDP and
HTTP cases in both modes. This also checks an incomplete HTTP request's
deadline, a complete request queued behind it, and the linked background
poller symbols.

Use `--http-workload` to boot the persistent HTTP variants and run the same
file requests against both backends. The script verifies responses after an
idle period and measures end-to-end latency for 40 additional requests per
variant. Combine it with `--compare-network-polling` and `--report` to capture
the workload and image measurements for both polling modes. HTTP reports
include guest time-stamp counter ticks for file setup before the listener starts.

To record measurements for the images that pass these checks, use Python 3.11
or later in the development container:

```sh
NETDEV=none MEM=1G MAKEFLAGS="CARGO_OSDK=$PWD/osdk/target/debug/cargo-osdk" \
    python3 kernel/libos/smoke_test.py --report /tmp/libos-report.json
```

The report records the source revision, toolchain, kernel and QEMU options,
target dependency closure and lockfile digest from the OSDK-generated build
workspace, ELF section sizes, and bootable ISO size. The report records
selected component paths and observed guest initialization outcomes in
separate fields. Both HTTP profiles serve the same bytes in this mode.
The archive is generated with
fixed metadata and its size and digest are recorded separately from the ISO.
For an exported tree without `.git`, pass `--source-commit` with the verified
source revision. The build images include debug information by default, so use
the section sizes for code and data comparisons.

## Inspect the selected components

```sh
cargo tree --locked --target x86_64-unknown-none -p aster-libos-hello
cargo tree --locked --target x86_64-unknown-none -p aster-libos-udp-echo
cargo tree --locked --target x86_64-unknown-none -e features -p aster-libos-udp-echo --features tcp
cargo tree --locked --target x86_64-unknown-none -p aster-libos-http
cargo tree --locked --target x86_64-unknown-none -p aster-libos-http --features files
```

The console example selects UART and the console registry. The network
example adds VirtIO networking and `aster-bigtcp` while omitting the other
VirtIO device drivers. The Linux ABI kernel selects those drivers through
the VirtIO `full` feature and uses the existing `make run_kernel` entry
point.

## Native writable ext2

Enable `aster-libos/ext2` to use `ext2::Ext2::mount(device, access)`
on a dedicated block device.
An application can create or open a regular file by absolute path,
read or write at a byte offset, and synchronize the volume.
The caller supplies Unix time in seconds for mutations and excludes other writers,
including overlapping partitions.
Open file handles borrow the mount.

The native profile accepts a clean ext2 volume with 4 KiB blocks,
Linux creator OS, dynamic revision, FILETYPE directory entries and no compatible feature bits.
The optional sparse-super and large-file volume bits are accepted.
The primary descriptor table must fit in one block, which allows up to 128 block groups.
A writable mount checks the allocation bitmaps and block ownership of all allocated inodes.
It supports ordinary files and directories with zero inode flags and no xattr blocks.
An ordinary file can use twelve direct data blocks, a singly indirect index,
and a doubly indirect index.
Its logical size is limited to 2 GiB minus one byte,
and its allocated blocks must fit in the volume.
A directory can use up to twelve direct blocks (48 KiB).
Reserved inodes with data and other inode types are outside the writable profile.
A failed device write fences the mount, and an interrupted update may require offline e2fsck.
The native backend uses the Asterinas ext2 disk layout with direct block I/O.

The [assembly test](ext2_assembly_test.py) includes the compatible image formatting command.
In the development container with KVM and the local OSDK on PATH,
run `python3 kernel/libos/ext2_assembly_test.py`.
It builds an external application, boots it with and without the provider,
tests write failures, verifies persistence across the direct and indirect
boundaries, and exercises truncate and removal of doubly indirect blocks.
It runs e2fsck and boots the Asterinas Linux ABI kernel to read the same disk
using its own ext2 driver.
Pass `--multi-group` to force the dense file fixture to span block groups.

## Use volatile writable files

Enable the `ramfs` feature and construct `aster_libos::files::ramfs::RamFs`
in the application task. Each instance starts with an empty root. Use
`create_dir` for parents, then `create` or `open` and offset-based reads and
writes. A write beyond EOF allocates and zeroes the gap. A read at or beyond
EOF returns zero and leaves the destination untouched. File handles borrow
the whole filesystem mutably. File data is held in memory until the
filesystem is dropped. File data growth can return an allocation error.
Directory and file-name metadata use the application's allocator failure
behavior. Use `remove_file` after releasing the file handle to delete an entry
and free its contents. Directory entries themselves last until the filesystem
is dropped.

Run `python3 kernel/libos/ramfs_assembly_test.py` in the development container
to exercise EOF and repeated creation and removal on both backends in an
external application. Native ext2 supports removing closed, singly linked
regular files. The harness boots each profile twice, checks dependency and
ELF selection, and verifies ext2 free counts and filesystem consistency.

## Run the Redis port

The [Redis port](ports/redis/README.md) builds Redis 8.8.0 from source and
runs its foreground in-memory TCP profile in a native QEMU/KVM guest.
