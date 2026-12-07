# NGINX static HTTP on Asterinas LibOS

This profile builds upstream NGINX 1.30.4 for a foreground single process
with an IPv4 TCP listener and a RAMFS document root. NGINX parses its
configuration and HTTP requests, drives its own event loop, and reads the
response from `/html/index.html` through WASI file operations. The
socket adapter connects NGINX's `poll` backend to LibOS socket events
and monotonic deadlines. Wasmi runs the compiled application.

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
forward. It checks the 32 KiB fixture, a missing path and a new TCP
connection. It then runs ApacheBench with 10,000 requests each at
concurrency 1 and 20. Add `--quick` to run the HTTP checks alone.

The supplied profile supports IPv4 static HTTP on RAMFS. Its application
compatibility layer rejects process signalling, identity changes,
shared-memory zones and outgoing sockets. The readiness path uses TCP
events and the per-request NGINX deadlines.
