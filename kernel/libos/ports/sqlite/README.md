# SQLite on native Asterinas LibOS

For the RAMFS `speedtest1` static ELF and verification check, see the
[native ELF profiles](../static-services.md).

## Static x86-64 ELF RAMFS probe

Build the short probe inside the project container with a musl cross compiler
and the SQLite 3.48.0 amalgamation. Use the same executable for both Asterinas
Linux ABI and the native LibOS image.

```sh
x86_64-unknown-linux-musl-gcc -O2 -static -DSQLITE_THREADSAFE=0 \
    -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_MAX_MMAP_SIZE=0 \
    -DSQLITE_TEMP_STORE=3 -I"$amalgamation" \
    elf-probe.c "$amalgamation/sqlite3.c" -lm -o sqlite-probe.elf
bash ../memcached/build-image.sh --sqlite sqlite-probe.elf "$out/native"
```

The LibOS image starts the ELF with `/volume/probe.db`. Add
`libos.sqlite_memory=1` to its kernel command line for the in-memory control.
On Asterinas Linux ABI, mount a fresh tmpfs at `/volume` and run
`sqlite-probe.elf /volume/probe.db` or `sqlite-probe.elf :memory:`.

The file probe uses DELETE rollback journaling and FULL synchronous mode. It
prints populate, initial commit, 21 small commits and three query timings in
microseconds. Successful runs end with `SQLITE_ELF_OK`. In file mode, the
probe also checks two connections in one process for writer contention,
rollback after a write, and integrity after close and reopen. The ELF file
adapter serves regular files directly under `/volume`. It supports the
single-process rollback journal workload.

For a persistent ELF probe use
`bash ../memcached/build-image.sh --sqlite-ext2 STATIC_ELF NEW_OUTPUT`
and attach the ext2 volume as VirtIO block device `vda`. The adapter looks
up regular files on that volume, including rollback journals left by a
previous process. File creation reserves its inode before returning.
By default, successful writes are synchronized and the volume uses the
per-commit clean policy. To opt into write coalescing for this workload:

```sh
bash ../memcached/build-image.sh --sqlite-ext2 \
    --kcmd-args=libos.ext2_clean_policy=until-unmount \
    --kcmd-args=libos.sqlite_ext2_writes=buffered STATIC_ELF NEW_OUTPUT
```

The clean policy accepts `per-commit` or `until-unmount`. A successful
guest shutdown drains pending writes, closes the files and marks the volume
clean. Check and repair an unclean volume offline before native read-write
recovery after an interrupted guest. The write mode accepts `synchronous`
(default), `journal` (buffer rollback journal files) or `buffered` (buffer
both journal and database writes). Each buffered inode coalesces up to
64 KiB of contiguous writes. Reads and sizes see pending changes across
file descriptors. A successful file or volume sync persists pending data.
Errors allocating data blocks may surface when the pending writes are
flushed. File creation still reports inode exhaustion at open.

With either buffered write mode, add
`--kcmd-args=libos.sqlite_ext2_journal_create=deferred` to combine a new
rollback journal's directory entry and inode with its first data writeback.
Opening the journal still reserves its inode and directory space, and
other descriptors can immediately find the empty file. The first successful
journal sync persists both creation and data. A conflicting ext2 mutation,
sync or orderly shutdown can publish an empty journal earlier. The default
`libos.sqlite_ext2_journal_create=synchronous` persists creation before
returning from open.

To reproduce hot-journal recovery, build `elf-recovery.c` with the same
SQLite amalgamation and flags as `elf-probe.c`. On Linux run
`elf-recovery /absolute/path/probe.db --prepare` in a fresh directory.
It exits at journal deletion after the database write. Copy both files to
the root of a clean ext2 fixture and boot the same ELF with `--sqlite-ext2`.
Success requires `SQLITE_ELF_RECOVERY_OK value=42` and removal of the journal.

Build `elf-file-errors.c` as a static ELF to exercise the descriptor error
paths. Boot it twice on the same writable ext2 fixture: expect
`FCHMOD_VISIBLE_OK`, then `PERSISTED_MODE_OK`. On a valid ext2 fixture with
no free inodes expect `NOSPACE_AT_OPEN_OK`.

Build `elf-deferred-create.c` as a static ELF and boot it with deferred
journal creation. Two boots on the same writable fixture check reservation
conflicts, visibility across descriptors, and persistence. On a fixture
with no free inodes, expect `DEFERRED_OPEN_ENOSPC_OK`.

## WebAssembly transaction probe

This probe runs SQLite 3.45.1 with a custom VFS. Its eight file imports use
the same Rust operations on either RAMFS or ext2.

Build the module with the [SQLite amalgamation] and [WASI SDK 27].

```sh
sh build-wasm.sh "$wasi_sdk" "$amalgamation" "$PWD/transaction.wasm"
export SQLITE_PROBE_WASM="$PWD/transaction.wasm"
cargo osdk run --features ramfs
```

The first run creates a database and commits an insert using TRUNCATE journal
mode, which changes the journal length via the native regular-file API. It
switches to DELETE mode, closes and reopens the database, checks the value, and
runs `PRAGMA integrity_check`. It verifies that SQLite wrote the journal while
the database handle was open.

For ext2, use a new dedicated 16 MiB volume and preserve it across both runs.

```sh
disk=$(mktemp)
truncate -s 16M "$disk"
mke2fs -q -t ext2 -b 4096 -I 256 -O none,filetype "$disk"
disk_args="-drive file=$disk,format=raw,if=none,id=db -device virtio-blk-pci,drive=db,disable-legacy=on"
cargo osdk run --features ext2 --qemu-args="$disk_args"
cargo osdk run --features ext2 --qemu-args="$disk_args"
e2fsck -fn "$disk"
```

The SQLite ext2 port defaults to `libos.ext2_clean_policy=per-commit`.
Use `--kcmd-args=libos.ext2_clean_policy=until-unmount` to keep the volume
marked unclean until an orderly unmount. Successful file mutations still
flush their writes. After an interruption in this mode, check the volume
with e2fsck before mounting it again. The serial console reports the policy.

Native ext2 callers choose persistence per operation. Ordinary `File::write_at`
commits each write. For an allocated, aligned range, `begin_overwrite`
stages a batch of whole blocks until its caller invokes `sync` successfully.
Dropping the batch discards its staged writes.

The second ext2 boot verifies the committed value without creating a new
database. The module is limited to one connection on a dedicated mount and to
the paths `/probe.db` and `/probe.db-journal`. This probe uses fixed fixture time
and randomness, a 16 MiB Wasm memory limit, a 16 MiB limit per backing file, and
an instruction fuel budget.
For the deterministic rollback case, create a separate fresh disk with the
same options and replace `--features ext2` with `--features recovery-probe`
for both boots. The first boot commits the initial row, starts a second
transaction and interrupts SQLite after journal sync and a durable database
data-page write. The VMM exits without SQLite closing the database. The second
boot reports the journal size before opening the database, checks that the
original row survived and runs `PRAGMA integrity_check`. An interruption
during an ext2 metadata edit and concurrent connections are outside the
coverage of this probe, as is the complete `speedtest1` workload.

### I/O diagnostics

For a controlled comparison, build with `--features ext2-io-diagnostics`
and pass `--kcmd-args=libos.ext2_directory_cache=0` or
`--kcmd-args=libos.ext2_merge_allocation_writes=0`. Each switch accepts
`0` or `1` independently. Both optimizations default to enabled.
Diagnostic builds print both settings on the serial console.

## SQLite 3.48.0 benchmark

Build against the official [3.48.0 amalgamation] and [3.48.0 speedtest1 source].
Use the same compiled Wasm module with both file backends.

```sh
sh build-speedtest.sh "$wasi_sdk" "$amalgamation_3480000" "$speedtest1_c" "$PWD/speedtest.wasm"
export SQLITE_PROBE_WASM="$PWD/speedtest.wasm"
cargo osdk run --features ramfs,speedtest --kcmd-args=loglevel=error --kcmd-args=libos.sqlite_scale=1
```

For ext2, use `ext2,speedtest` and a fresh dedicated volume attached with the
same VirtIO arguments as above. The benchmark rejects an existing database.
Use `libos.sqlite_scale=1000` for the scale configured by Asterinas.
The harness enables the upstream verification hash and uses one connection,
SQLite's memory-backed temporary storage, and a limited console-only WASI
adapter. Case durations use the LibOS monotonic clock. For QEMU q35/OVMF
TCG, boot the image with `libos.clock=q35-acpi-pm` to calibrate that clock.
Set `libos.sqlite_cache_pages=<pages>` to pass a positive page count to
upstream `--cachesize`. The guest logs the selected page count or
`module default`. Wasm built from the current source uses the upstream
cache setting when the argument is omitted. Rebuild earlier Wasm modules
to enable the explicit cache option.
The Wasm memory, backing-file size and Wasmi execution fuel are bounded.
An optional fifth argument to `build-speedtest.sh` sets the Wasm linear-memory
limit in MiB. It defaults to 128 and accepts values from 128 through 1,024.
The full-size workload uses memory-backed temporary storage, including during
`VACUUM`. Use a limit of 1,024 MiB for the full-size run and budget guest memory
for linear-memory growth as well as the database and rollback journal.
The speedtest profile accepts `libos.sqlite_fuel=<count>` as a boot argument,
with a default of 80 billion and a maximum of 50 trillion.
The guest reports the fuel consumed, the configured budget, and the final size
of linear memory.
The speedtest profile also accepts `libos.sqlite_file_mib=<size>`, with a
default of 128 MiB and a maximum of 1,024 MiB per file.
For a full-size run, provision memory or disk space for the database and its
rollback journal together. The ext2 disk may require multiple block groups.

The full-size configuration below uses a 4 GiB guest and a 768 MiB ext2 volume.
The latter accommodates the database and journal observed together at this
scale. Run both backends against the same Wasm module and compare their
`Verification Hash` lines with the host reference.

```sh
sh build-speedtest.sh "$wasi_sdk" "$amalgamation_3480000" "$speedtest1_c" "$PWD/speedtest.wasm" 1024
export SQLITE_PROBE_WASM="$PWD/speedtest.wasm"
set -- --kcmd-args=loglevel=error --kcmd-args=libos.sqlite_scale=1000 \
    --kcmd-args=libos.sqlite_cache_pages=65536 \
    --kcmd-args=libos.sqlite_fuel=50000000000000 --kcmd-args=libos.sqlite_file_mib=512
cargo osdk run --release --features ramfs,speedtest --qemu-args="-m 4096M" "$@"

disk=$(mktemp)
truncate -s 768M "$disk"
mke2fs -q -t ext2 -b 4096 -g 32768 -N 3072 -I 256 -m 0 -O none,filetype "$disk"
disk_args="-drive file=$disk,format=raw,if=none,id=db -device virtio-blk-pci,drive=db,disable-legacy=on"
cargo osdk run --release --features ext2,speedtest --qemu-args="-m 4096M $disk_args" "$@"
```

### Paired Asterinas Linux ABI comparison

Build both executions from the same SQLite 3.48.0 amalgamation and
`speedtest1.c`. Use an x86-64 musl C toolchain for the Linux ABI ELF and
the same 1 GiB linear memory configuration for the native Wasm.

```sh
bash build-speedtest.sh "$wasi_sdk" "$amalgamation" "$speedtest1" "$PWD/speedtest.wasm" 1024
bash build-speedtest-linux.sh "$musl_cc" "$amalgamation" "$speedtest1" linux-elf
bash build-speedtest-linux-images.sh "$asterinas_iso" linux-elf/sqlite-speedtest1.elf linux
bash build-speedtest-native-images.sh speedtest.wasm native
python3 -B compare-speedtest.py native linux short --scale 1
python3 -B compare-speedtest.py native linux full-ramfs --scale 1000 --backend ramfs --repeats 3
python3 -B compare-speedtest.py native linux full-ext2 --scale 1000 --backend ext2 --repeats 2
python3 -B report-speedtest.py full-ramfs/summary.json full-ext2/summary.json >comparison.md
```

The runs set 4 KiB pages, DELETE rollback journals, a 65,536-page cache,
FULL synchronization and memory-backed temporary storage. They use SQLite's
Unix VFS over Asterinas tmpfs or ext2 on the Linux ABI side. The native side
uses Wasmi and the LibOS regular-file interfaces for RAMFS or ext2.

The benchmark markers bracket the same upstream entry point. The runner
timestamps both markers on the host, records the guest duration and case
times, and keeps VM startup separate. It copies the same initial ext2 image
for each trial, verifies filesystem and database integrity after guest exit,
then removes the disposable volume after saving the checks.

[SQLite amalgamation]: https://www.sqlite.org/2024/sqlite-amalgamation-3450100.zip
[WASI SDK 27]: https://github.com/WebAssembly/wasi-sdk/releases/tag/wasi-sdk-27
[3.48.0 amalgamation]: https://www.sqlite.org/2025/sqlite-amalgamation-3480000.zip
[3.48.0 speedtest1 source]: https://github.com/sqlite/sqlite/blob/version-3.48.0/test/speedtest1.c
