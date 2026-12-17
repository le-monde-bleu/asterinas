# NGINX static HTTP on Asterinas LibOS

For the static musl ELF server and ApacheBench, see the
[native ELF profiles](../static-services.md). The instructions below use WASI.

This profile builds upstream NGINX 1.30.4 for a foreground single process
with an IPv4 TCP listener and a RAMFS document root. NGINX parses its
configuration and HTTP requests, drives its own event loop, and reads the
response from `/html/index.html` through WASI file operations. The
socket adapter connects NGINX's `poll` backend to LibOS socket events
and monotonic deadlines. Wasmi runs the compiled application.

The listener selects 16 KiB receive and 32 KiB send queues for its
incoming connections. This keeps the queues large enough for the
VirtIO MTU and reduces memory retained while connections close.

Run inside the Asterinas development container with the repository's
OSDK installed and WASI SDK 27.0 unpacked. Download the pinned tarball
from [nginx.org](https://nginx.org/download/nginx-1.30.4.tar.gz).

```sh
curl -fLO https://nginx.org/download/nginx-1.30.4.tar.gz
bash kernel/libos/ports/nginx/build.sh nginx-1.30.4.tar.gz /path/to/wasi-sdk-27.0 /tmp/nginx-image
python3 kernel/libos/ports/nginx/check-http.py \
    /tmp/nginx-image/image/aster-libos-nginx-osdk-bin.iso \
    /path/to/OVMF.fd /tmp/nginx-check
```

The build verifies the upstream archive digest and assembles the image in
a new output directory. The test starts QEMU/KVM with a loopback TCP
forward. It checks the 32 KiB fixture, two missing paths and a new TCP
connection. For each ApacheBench case it boots the same image afresh,
checks HTTP, then sends 10,000 requests at the selected concurrency of
1 or 20. Add `--quick` to run the HTTP checks alone. To use the
repository benchmark's direct network path, pass `--tap-interface`
with a prepared TAP interface connected to the guest at 10.0.2.15.

The supplied profile supports IPv4 static HTTP on RAMFS. Its application
compatibility layer rejects process signalling, identity changes,
shared-memory zones and outgoing sockets. The readiness path uses TCP
events and the per-request NGINX deadlines.
