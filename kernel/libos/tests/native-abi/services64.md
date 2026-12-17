# Static Linux service profiles

The three x86-64 musl executables enter user mode through the same native ELF
guest as Memcached. Build on Linux with Bash, OSDK and the musl cross tools.
Use fresh output paths. From the repository root, with source paths in the
environment, run

```bash
set -eu
port=kernel/libos/ports/memcached
testdir=kernel/libos/tests/native-abi
cc=x86_64-unknown-linux-musl-gcc
bash "$port/build-static-service.sh" nginx "$NGINX_TARBALL" out-nginx
bash "$port/build-static-service.sh" redis "$REDIS_TARBALL" out-redis
bash kernel/libos/ports/sqlite/build-speedtest-linux.sh "$cc" "$SQLITE_AMALGAMATION" "$SPEEDTEST_C" out-sqlite-speedtest
cp out-sqlite-speedtest/sqlite-speedtest1.elf out-sqlite-speedtest/sqlite-speedtest.elf
for app in nginx redis sqlite-speedtest; do
    elf=out-$app/$app.elf
    bash "$port/build-image.sh" --"$app" "$elf" "image-$app"
    python3 "$testdir/services64.py" "$app" "$elf" "linux-$app" --linux
    python3 "$testdir/services64.py" "$app" image-"$app"/image/*.iso "guest-$app"
done
```

The Nginx 1.30.4 and Redis 8.8.0 source tarball digests are checked by the
build script. Use SQLite 3.48.0 and the matching test/speedtest1.c.
The runner requires KVM, QEMU, /root/ovmf/release/OVMF.fd, ab, redis-benchmark
and Python with assertions enabled. It saves serial output in a new directory.
Redirect stdout and stderr to a separate log for each run. The example uses
the default boot log level. For teardown checks build with loglevel=info if
early console output is unavailable.

* Nginx runs in the foreground with select, one process, 256 worker connections
  and a 32768-byte file. Inspect /index.html and the denied /nginx.conf path.
  Pass --keep to test HTTP keep-alive. The harness terminates QEMU after the
  post-load check. This does not exercise a graceful Nginx shutdown.
* Redis uses one isolated test interface with no password, protected mode off,
  no AOF or scheduled RDB, and 128 clients maximum. Use only the runner’s
  isolated TAP or loopback-forwarded QEMU network. Never bridge this image.
  It verifies PING, SET, GET, DEL, malformed command recovery and SHUTDOWN
  NOSAVE. The 20-client run has exhibited intermittent resets. Archive
  failures and do not report only successful latency samples.
* SQLite uses size 1, 65536 cache pages, 4096-byte pages, DELETE journal,
  --verify and a RAMFS database in the guest. The hash is specific to these
  inputs. No Valgrind or hardware event accounting is performed.

The network defaults are -n 1000 -c 10. Use separate fresh runs for
-n 10000 -c 20. The network controls differ between Linux loopback and
QEMU user networking. Do not interpret the difference as kernel overhead.
The generic kernel, WASI and Rust application ports are separate targets.

## Concurrent services and graceful exit

Use --tap for concurrent guest acceptance. Python 3.12+ on Linux needs
network namespace and TAP creation privileges, /dev/net/tun and iproute2.
The runner unshares a fresh namespace before opening sockets. It adds
10.0.2.2/24 on tap0 without bridging or forwarding. The benchmark talks
directly to 10.0.2.15. The namespace expires with its processes. Failure
to set up isolation stops the run. The default user network remains available
for comparison. Its hostfwd listener can overflow before SYN reaches the guest.
ListenOverflows and ListenDrops are namespace-wide deltas. Redis TAP trials
also require each reported maximum below 1000 ms as a local regression gate.

```sh
python3 "$t/services64.py" redis "$REDIS_ISO" redis20 --tap -n 10000 -c 20
python3 "$t/services64.py" redis "$REDIS_ISO" redis50 --tap -n 10000 -c 50
bash "$port/build-image.sh" --nginx-quit-check "$NGINX_ELF" out-quit
python3 "$t/services64.py" nginx "$QUIT_ISO" drain --tap --quit-check
```

Set t to kernel/libos/tests/native-abi. Use the same static ELF in both
nginx images. In the single-process test only, the first positive stream
receive retires the listener. A partial header keeps the request active
while a second connection must fail. The client finishes the header,
checks every body byte and closes its keep-alive socket. On return to
select with no published streams the guest delivers SIGQUIT and EINTR.
Require nginx's own signal log, success exit and release markers before
harness cleanup. This is coordinated admission control, limited to a single
foreground process. The test handler permits null siginfo and ucontext.
It does not implement general SA_SIGINFO or master/worker shutdown.
