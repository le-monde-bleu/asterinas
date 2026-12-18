# H7 local runtime checks

Run from kernel/libos/tests/native-abi with Python 3.10+, Git and unstripped x86-64
kernel ELFs. Use a frozen source export with dependencies present. hits71.py
creates a sibling copy and instruments nine library entry points. It never needs
an application or kernel image from an untrusted source.

```sh
python3 hits71.py "$SNAPSHOT" "$DIAGNOSTIC"
"$MUSL_CC" -O2 -static -Wall -Werror -pthread hits71.c -o hits71
"$MUSL_CC" -O2 -static -Wall -Werror timer71.c -o timer71
```

Build the default kernel (K) from each tree, with BusyBox init running hits71
from a tmpfs-backed /volume. For the guest (G) use the nginx profile to provide
both RAMFS and networking. Use hits71 as the embedded static ELF. Use an
isolated QEMU user network with restrict=on and no forwards, one virtio-net
interface at 10.0.2.15 and a private test volume. For the separate K-only
timer71 run, no NIC is needed. Check child exit status even if init exits
successfully. The same executable must be used on both sides for each pair.

Use **different CARGO_TARGET_DIR paths and fresh output directories** for
ordinary and diagnostic builds, even if they are privately mounted at the same
source path. Check final ELF contents before boot.

```sh
python3 symbols71.py "$PLAIN_ELF"
python3 symbols71.py --diagnostic "$MARKED_ELF"
```

Use the getpid snapshots strictly between HIT begin and HIT done. Counters are
relaxed machine-wide invocation counts. They include background activity and
are not suitable for timing or attribution to a particular thread. K reserves
work on the timer path. The G network worker takes pending work. Its count
includes checks that found no work. Count only increments and verify outputs
in ordinary builds separately.

For the archived run, pass the directory containing logs, markers, images.sha256,
H71 and deps. The output argument for inventory71.py must be new. It uses
tree-sitter 0.27.0 and tree-sitter-rust 0.24.2 with full Git history.

```sh
python3 verify71.py "$EVIDENCE" "$REPO"
python3 inventory71.py "$REPO" "$NEW_OUTPUT"
```

The inventory groups functions by path, enclosing module or type, and name.
Code rows contain a non-comment syntax token. Counts include test and
conditional code. A removed symbol may be a rename, and retained signatures
may delegate new work. Do not infer transferred logic from the totals alone.
