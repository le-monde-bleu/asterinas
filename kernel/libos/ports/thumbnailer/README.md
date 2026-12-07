# SeBS 210.thumbnailer

The standalone guest check uses the SeBS C++ fast thumbnail function at
`a7181a5576025234eb9c35c3269c37bbaacdf9ae`, OpenCV 4.5.0, and libjpeg-turbo
3.0.1. Use the upstream `benchmarks/200.multimedia/210.thumbnailer/cpp` directory
and the JPEG `6_astronomy-desktop-wallpaper-evening-1624438.jpg` from the SeBS
`benchmarks-data` revision `523644ddee690ea5bedc1201406744380dc47848`. The fixture's
SHA-256 is `4b00ab84aef528c6d2d49e4d812522b6b41aa1d4dcf6378e4af11ba5dbe39127`.

Run the following from this directory in the Asterinas development container.
The build uses CMake, Ninja, NASM, and an x86-64 musl C/C++ toolchain.

```sh
bash build-static.sh "$sebs_cpp" "$jpeg_tarball" "$opencv_tarball" "$musl_cc" "$musl_cxx" static
bash build-linux-reference.sh "$asterinas_iso" static/thumbnail.elf "$input" linux
bash build-image.sh static/thumbnail.elf "$input" native
bash check-images.sh linux/reference.iso native/image/aster-libos-thumbnailer-osdk-bin.iso \
    static/thumbnail.elf "$input" static/jpeg/bin/djpeg "$ovmf" results
```

Both guests run the same ELF with a 200 × 200 bounding box. The Linux ABI guest
redirects a file to standard input. The native guest supplies the image through
the ELF runner's standard input. The `--hex` option frames the JPEG for serial
capture. The check uses libjpeg-turbo to decode all three JPEGs and compares
their dimensions and pixel digests. It saves each original JPEG and its digest.

## HTTP function

Build the HTTP image with the same static build script, then run
`bash build-http-image.sh static/thumbnail.elf http`. The guest listens on
port 8000. Configure a read-only VirtIO filesystem with tag `aster-virtiofs`
and an ext2 output disk at `vda`. The input key is relative to the export.
Create the output directory on the ext2 volume before starting the guest.

`POST /invoke` takes the SeBS event shape:

```json
{
  "bucket": {"bucket": "thumbnailer", "input": "in", "output": "out"},
  "object": {"key": "original.jpg", "width": 200, "height": 200}
}
```

URL-encode the returned `result.key` in `GET /result?key=...` to retrieve the JPEG.
The response reports input read, compute, JPEG encode, and ext2 save durations
in microseconds. The HTTP server reuses one computation task across calls.

Run `python3 -B check-http.py IMAGE INPUT_JPEG REFERENCE_JPEG NEW_OUTPUT_DIR`
in a privileged development container. The check uses a read-only bind mount
with virtiofsd, exercises two invocations on one guest, and verifies that an
ext2 write failure leaves the output directory empty.

## Input delivery comparison

```sh
bash build-archive-image.sh "$http_iso" "$input" archive
python3 -B check-http.py "$http_iso" "$input" "$reference" paired-inputs \
    --archive-image archive/archive.iso --repeats 3
```

The archive image carries the same guest kernel and a raw `newc` module.
The benchmark starts a fresh VM and copies the same initial ext2 volume for
each run. It alternates input configurations and exercises one and sixteen
invocations per guest. Cold latency starts immediately before launching QEMU
and ends after the first JPEG has been retrieved and verified. Host export
preparation takes place before this window. Each subsequent invocation
records its POST and GET latency and the guest phase timings.
