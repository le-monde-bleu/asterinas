# Native ABI probes (x86-64, static musl)

Run build-probes.sh with a SQLite 3.48.0 amalgamation directory and a fresh output path. Use the same output on both sides. The fixture hash depends on the Python SQLite version.

* N combines time, fixed byte reads, cross-page errors, sequential position, dup, SQLite reopen, transactions and a final lowered file limit. Require SUITE OK and successful application exit. Run on a fresh writable /volume with /volume/probe.db as argv[1].
* H and U take no arguments. H checks the low 32 bits of clock IDs. U deliberately raises a user exception. Build with --clock and require one begin and end pair. U must exit as failure without dispatching the exception as a syscall.
* J opens the fixed database read-only and reports the main database xRead calls observed after open. The pread wrapper also includes the initial header read.
* I requires the disposable audit overlay below. It pauses an in-flight read across close and reuse of the same descriptor. Never run the overlay in a deployed system.

## Diagnostic images only

Export a clean Linux source snapshot into a new directory without .git, place a marker named .native-abi-test-copy at its root and run python3 audit.py SNAPSHOT K or python3 audit.py SNAPSHOT G. For G, also run python3 lifetime.py SNAPSHOT. Use different snapshots for K and G. The overlays add bounded scheduling waits at three selected offsets, traces, and Guest weak-reference observations. Do not run I on its own or use diagnostic images for timing.

Require the first gate for offset 10002 at phase 1, offsets 10003 and 10001 at phase 2, FD IDENTITY OK, FD OK and successful exit. On G verify old_released and space_released. A timeout or missing gate invalidates the run. Confirm notification callbacks at offset 8001 only among the three checks 8001, 20001 and 8002. G has no VFS subscribers.

Use independent normal images for N. K uses initramfs and tmpfs. For G use the memcached port builder with --sqlite, which selects RAMFS and excludes networking. Run in an isolated VM, never point the probes at an existing database.
