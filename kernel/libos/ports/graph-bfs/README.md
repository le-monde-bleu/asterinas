# SeBS 503.graph-bfs

The ELF invokes the SeBS C++ function at
`a7181a5576025234eb9c35c3269c37bbaacdf9ae`. Use its
`benchmarks/500.scientific/503.graph-bfs/cpp/main.cpp`,
`input.py`, and `benchmarks/wrappers/aws/cpp/utils.hpp`.
The build uses igraph 0.10.15 with OpenMP disabled and RapidJSON 1.1.0.
Put the pinned `main.cpp` and `utils.hpp` in the same source directory.

```sh
bash build-static.sh "$sebs_cpp" "$igraph_tarball" "$rapidjson_tarball" \
    "$musl_cc" "$musl_cxx" static
bash build-linux-reference.sh "$asterinas_iso" static/graph-bfs.elf linux
bash build-image.sh static/graph-bfs.elf native
bash check-native.sh native/image/aster-libos-graph-bfs-osdk-bin.iso \
    "$sebs_input_py" "$ovmf" native-results
```

Boot `linux/reference.iso` with one vCPU and 1 GiB of memory to run all three
sizes. Allow 240 seconds for the serial capture of the largest JSON frame.
Pass the captured output to
`python3 verify.py "$sebs_input_py" SERIAL_LOG NEW_OUTPUT 10 10000 100000`.
The verifier extracts each complete frame and calls the upstream C++ result
validator with seed 42. The native check uses one kernel and separate GRUB
arguments for the three sizes.

## HTTP service and paired launches

Build the HTTP image with `bash build-image.sh --http static/graph-bfs.elf http`.
The service accepts `POST /invoke` on port 8000 with a JSON object containing
`size` and `seed`. The response carries the upstream result and measurements,
with serialization time in the `X-SeBS-Serialization-Us` header.

```sh
image=http/image/aster-libos-graph-bfs-http-osdk-bin.iso
python3 -B check-http.py "$image" "$sebs_input_py" verified
output=$(realpath -m direct)
(cd http/guest && cargo osdk build --release --boot-method vmm-direct \
    --grub-boot-protocol linux --output "$output" --features graph-bfs-http)
python3 -B check-http.py "$image" "$sebs_input_py" boot-pairs \
    --direct "$output/aster-libos-graph-bfs-http/aster-libos-graph-bfs-http-osdk-bin"
```

The paired check uses an isolated TAP namespace for each VM and validates
the complete JSON for every request. Both boot profiles use one vCPU,
1 GiB, KVM, and the same embedded graph BFS ELF.
