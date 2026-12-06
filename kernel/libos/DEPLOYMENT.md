# Build and deploy an external LibOS storage application

Use an Asterinas development container and a checkout of `refactor/libos`
at the source revision you want to deploy. A fresh example workspace uses
the public LibOS interfaces and has one Cargo feature for each storage profile.
The runtime supports x86_64, a single vCPU, OVMF and QEMU/KVM.

From the Asterinas checkout, build the matching OSDK and create the external
workspace in a new directory. The new application's `Cargo.toml` refers to
this checkout by absolute path.

```sh
asterinas=$PWD
revision=$(git rev-parse HEAD)
work=$(mktemp -d)
osdk_target="$work/osdk-target"
OSDK_LOCAL_DEV=1 cargo build --locked --manifest-path "$asterinas/osdk/Cargo.toml" \
    --target-dir "$osdk_target" --bin cargo-osdk
export PATH="$osdk_target/debug:$PATH"
test "$(command -v cargo-osdk)" = "$osdk_target/debug/cargo-osdk"
python3 "$asterinas/kernel/libos/new_storage_app.py" "$work/storage"
cd "$work/storage"
export CARGO_TARGET_DIR="$work/target"
```

Keep the source-built OSDK first on `PATH` when building the external app.
`OSDK_LOCAL_DEV=1` takes effect when compiling OSDK. It makes the generated
base crate use OSTD and the allocator crates from this checkout. An OSDK
built in registry mode can resolve a second copy of OSTD from the registry
alongside the app's path dependency and fail with conflicting allocators.

Build and export each profile while its OSDK bundle is current. The exported
directory includes the ISO, its SHA-256, the target dependency report and a
standalone QEMU launcher. The `ext2` profile takes an external disk.

```sh
bundle="$CARGO_TARGET_DIR/osdk/aster-libos-storage-app"
for profile in ramfs ext2; do
    cargo osdk build --features "$profile" --kcmd-args=libos.component_trace
    python3 "$asterinas/kernel/libos/release.py" export "$bundle" "$work/$profile" \
        --profile "$profile" --revision "$revision"
done
```

Copy the release directories to the deployment host. It needs Python 3.11 or
later, QEMU, access to KVM and an OVMF firmware file. In the examples below
set `ovmf` to that file and run from the directory containing both releases.

```sh
python3 ramfs/release.py run ramfs --ovmf "$ovmf"
```

For the persistent profile, create a new disk image. Preserve that image
between the two launches to observe the write and subsequent readback.

```sh
disk=$(mktemp "$PWD/storage.XXXXXXXX")
truncate -s 16M "$disk"
mke2fs -q -t ext2 -b 4096 -I 256 -O none,filetype "$disk"
python3 ext2/release.py run ext2 --ovmf "$ovmf" --disk "$disk"
python3 ext2/release.py run ext2 --ovmf "$ovmf" --disk "$disk"
```

A successful launch exits zero. The RAMFS guest prints `volatile file verified`.
The first ext2 launch prints `persistent file written`, and the second prints
`persistent file read back`.

Both profiles use the same regular-file operations from `files::writable`.
The application checks offset writes, short reads at EOF, and removal of the
temporary `/scratch` file. It preserves `/message` for the ext2 readback.
Use a dedicated demonstration volume for these paths.

### File-backed HTTP

The picoserve port accepts `file-ramfs` or `file-ext2`. Both profiles serve the
same test files at `/4096bytes.html`, `/32768bytes.html` and `/65536bytes.html`.
The acceptance script supplies an empty ext2 volume for that profile and
checks the file contents, a short file and a missing file. The following
uses the port's existing loopback forwarding and saves the resolved image
configuration.

```sh
python3 kernel/libos/http_release_test.py --polling concurrent \
    --file-backend ramfs --file-size 32768 --requests 120 --concurrency 4 \
    --report /tmp/libos-http-ramfs.json
python3 kernel/libos/http_release_test.py --polling concurrent \
    --file-backend ext2 --file-size 32768 --requests 120 --concurrency 4 \
    --report /tmp/libos-http-ext2.json
```

In an isolated network namespace with `libos-test` configured as a TAP
interface at `10.0.2.2/24`, pass `--network tap` to use the virtual NIC directly.

Run the polling comparison from the development container with access to
KVM, TAP, and network namespaces. Cache both HTTP profiles first if the
container needs network access to resolve dependencies. The comparison
alternates the run order and keeps a report for each guest as well as a paired
summary.

```sh
CARGO_NET_OFFLINE=true python3 kernel/libos/http_polling_comparison.py \
    /tmp/libos-http-polling --pairs 3 --requests 300
python3 kernel/libos/network_contract_test.py --report /tmp/libos-udp-contract.json
```

Create standalone source workspaces for the same network apps using the
locked Asterinas checkout as their library source. The export retains the
individual OSDK profiles and the Asterinas toolchain pin.

```sh
work=$(mktemp -d)
python3 kernel/libos/export_network_app.py http "$work/http"
python3 kernel/libos/export_network_app.py udp "$work/udp"
(cd "$work/http" && cargo osdk build --features concurrent-http,file-ramfs)
(cd "$work/http" && cargo osdk build --features concurrent-http,file-ext2)
(cd "$work/udp" && cargo osdk build --features background-net)
```

### Cold HTTP instances and direct boot

From the development container, build both boot profiles from the same
exported HTTP application. Keep both bundle directories and their generated
Cargo workspaces until the experiment reports have been saved.

```sh
work=$(mktemp -d)
python3 kernel/libos/export_network_app.py http "$work/http"
(
    cd "$work/http"
    for profile in grub direct; do
        if [ "$profile" = direct ]; then
            set -- --boot-method vmm-direct --grub-boot-protocol linux
        else
            set -- --boot-method grub-rescue-iso --grub-boot-protocol multiboot2
        fi
        cargo osdk build "$@" --output "$work/$profile" --scheme tap \
            --features concurrent-http,file-ramfs --qemu-args="-accel kvm" \
            --kcmd-args=loglevel=error --kcmd-args=libos.component_trace
    done
)
python3 kernel/libos/http_instance_bench.py \
    "$work/grub/aster-libos-picoserve" "$work/instances" \
    --source-commit "$(git rev-parse HEAD)"
python3 kernel/libos/http_boot_comparison.py \
    "$work/grub/aster-libos-picoserve" "$work/direct/aster-libos-picoserve" "$work/pairs"
```

Each trial boots one guest in its own TAP network namespace, validates every
32 KiB response, and terminates QEMU. The direct profile passes a Linux
boot-format image to the same VMM and firmware. The GRUB profile boots its
Multiboot2 ISO as a CD-ROM. The paired report expresses the direct result as a
percentage change from GRUB, with negative values for shorter durations.
