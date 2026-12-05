# SQLite transaction on native Asterinas LibOS

This port runs SQLite 3.45.1 as a WebAssembly module in a native LibOS image.
SQLite calls a small VFS implemented alongside the probe. Its eight file
imports use the same Rust operations on either RAMFS or ext2.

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

[SQLite amalgamation]: https://www.sqlite.org/2024/sqlite-amalgamation-3450100.zip
[WASI SDK 27]: https://github.com/WebAssembly/wasi-sdk/releases/tag/wasi-sdk-27
