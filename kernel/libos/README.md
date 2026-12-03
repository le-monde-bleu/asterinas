# Asterinas LibOS

A LibOS application is a `no_std` crate linked with `aster-libos` and the OS
services it selects through Cargo features. It boots through `#[ostd::main]`.
The runtime initializes the selected components, runs the application in an
OSTD task, and powers off when the application returns its exit code.

The examples target single-vCPU x86_64 QEMU guests. Both boot without a
filesystem image.

## Run the examples

Use the Asterinas development container. Install the repository's OSDK from
the repository root if needed.

```sh
cargo install --path osdk --locked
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

The UDP example's OSDK configuration declares `earlycon` in
`run.boot.required_kcmd_args`. OSDK checks for that kernel argument before
building the image. The x86 VirtIO network configuration links the early
command-line parser, which uses `earlycon` to initialize the UART used by
the console service.

## Run the smoke checks

From the repository root in the development container, run:

```sh
python3 kernel/libos/smoke_test.py
```

The script checks the serial output, UDP reply, exit status, and linked
components, including TCP symbols in the two UDP builds. It also runs the
repository's Linux ABI boot test with its initramfs. Use `--libos-only` to run
just the LibOS checks.

## Inspect the selected components

```sh
cargo tree --locked --target x86_64-unknown-none -p aster-libos-hello
cargo tree --locked --target x86_64-unknown-none -p aster-libos-udp-echo
cargo tree --locked --target x86_64-unknown-none -e features -p aster-libos-udp-echo --features tcp
```

The console example selects UART and the console registry. The network
example adds VirtIO networking and `aster-bigtcp` while omitting the other
VirtIO device drivers. The Linux ABI kernel selects those drivers through
the VirtIO `full` feature and uses the existing `make run_kernel` entry
point.
