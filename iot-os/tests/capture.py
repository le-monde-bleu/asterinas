# SPDX-License-Identifier: MPL-2.0
"""Independently check QEMU Ethernet captures against host UDP transcripts."""
from collections import Counter
from pathlib import Path
import struct
import sys


def packets(path):
    with path.open("rb") as stream:
        magic, *_, link = struct.unpack("<IHHIIII", stream.read(24))
        assert magic == 0xa1b2c3d4 and link == 1
        while header := stream.read(16):
            _, _, n, total = struct.unpack("<IIII", header)
            assert n == total <= 1514
            frame = stream.read(n)
            assert len(frame) == n
            yield frame


def checked(blob):
    if len(blob) % 2:
        blob += b"\x00"
    value = sum(v for v, in struct.iter_unpack("!H", blob))
    while value > 65535:
        value = (value >> 16) + (value & 65535)
    return value == 65535


def verify(folder, name):
    transcript = [line.split() for line in (folder / (name+".frames")).read_text().splitlines()]
    reqs = Counter(bytes.fromhex(a) for a, _ in transcript)
    replies = Counter(bytes.fromhex(b) for _, b in transcript if b != "timeout")
    assert sum(reqs.values()) == sum(replies.values()) + 8
    assert {int.from_bytes(r[4:8], "big") for r in replies} == set(range(1, 135))
    arp = set()
    guest = bytes([10, 0, 2, 15])
    host = bytes([10, 0, 2, 2])
    rx = tx = 0
    for frame in packets(folder / (name+".pcap")):
        if frame[12:14] == b"\x08\x06":
            arp.add(frame[21])
            continue
        assert frame[12:14] == b"\x08\x00"
        ip = frame[14:34]
        assert ip[0] == 69 and ip[9] == 17 and checked(ip)
        size = int.from_bytes(ip[2:4], "big") - 20
        udp = frame[34:34+size]
        assert size == len(udp) == int.from_bytes(udp[4:6], "big")
        pseudo = ip[12:] + bytes([0, 17]) + udp[4:6]
        if ip[12:] == guest+host:
            assert udp[:2] == b"\x27\x66" and checked(pseudo+udp)
            replies[udp[8:]] -= 1
            tx += 1
        else:
            assert ip[12:] == host+guest and udp[2:4] == b"\x27\x66"
            assert udp[6:8] == bytes(2) or checked(pseudo+udp)
            reqs[udp[8:]] -= 1
            rx += 1
    assert {1, 2} <= arp
    assert not any(reqs.values()) and not any(replies.values())
    assert rx == tx + 8
    print(f"PASS {name} capture ARP + IPv4 checksums + UDP payloads rx={rx} tx={tx}")


if __name__ == "__main__":
    for image in sys.argv[2:] or ["fifo-udp", "priority-udp"]:
        verify(Path(sys.argv[1]), image)
