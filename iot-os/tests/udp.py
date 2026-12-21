# SPDX-License-Identifier: MPL-2.0
"""Only the local UART ends a test. All application requests use UDP."""
from pathlib import Path
import re
import socket
import struct
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from board import Board, QEMU, OUT, NIC, SUCCESS


def request(seq, kind=3, value=40):
    return struct.pack("!2sBBII", b"IO", 1, kind, seq, value)


def response(req, count, event=0, result=0, code=0):
    return req[:8] + struct.pack("!BBHI", code, event, result, count)


def exercise(s, trace):
    def record(req, data):
        trace.write(f"{req.hex()} {data.hex()}\n")

    def exchange(req, expected):
        s.send(req)
        actual = s.recv(1024)
        record(req, actual)
        assert actual == expected, (actual, expected)

    first = request(1, 3, 20)
    # QEMU may queue the first datagram while it learns the guest MAC.
    # Keep one request outstanding, retry the SAME sequence and account for
    # delayed copies. Discard the first valid answer to simulate reply loss.
    s.settimeout(0.5)
    copies = 0
    for attempt in range(3):
        s.send(first)
        try:
            lost = s.recv(128)
        except TimeoutError:
            print("TIMEOUT seq=1 attempt", attempt+1, flush=True)
            continue
        assert lost == response(first, 1, 5)
        record(first, lost)
        copies += 1
        break
    assert copies, "no UDP reply after address resolution"
    s.send(first)
    s.settimeout(3)
    # Every send (including an address-resolution retry) can produce one
    # reply. Silence for 250 ms did not imply the backlog had been drained.
    # Keep the normal exchange deadline until all outstanding replies arrive.
    sent = attempt + 2
    while copies < sent:
        try:
            actual = s.recv(128)
        except TimeoutError:
            break  # UDP can also drop a request during address resolution.
        assert actual == response(first, 1, 5)
        record(first, actual)
        copies += 1
    print(f"initial requests={sent} replies={copies}", flush=True)
    assert copies >= 2
    s.settimeout(3)
    conflict = request(1, 4, 0)
    exchange(conflict, response(conflict, 1, code=1))
    wet = request(2, 3, 60)
    exchange(wet, response(wet, 2, 6, 7))
    exchange(first, response(first, 2, code=1))
    empty = request(3, 4, 0)
    exchange(empty, response(empty, 3))
    dry = request(4, 3, 15)
    exchange(dry, response(dry, 4, 5, 8))
    print("PASS dry, replay, conflict, wet, stale, control, empty", flush=True)
    s.settimeout(0.25)
    for msg in (b"bad", first[:-1], first+b"x", request(0), request(5, 7),
                request(5, 3, 101), request(5, 4, 2), b"x"*1200):
        s.send(msg)
        trace.write(f"{msg.hex()} timeout\n")
    try:
        raise AssertionError(s.recv(128))
    except TimeoutError:
        pass
    s.settimeout(3)
    recovery = request(5, 4, 1)
    exchange(recovery, response(recovery, 5))
    print("PASS malformed timeout and recovery", flush=True)
    count = 5
    busy = 0
    for start in range(6, 134, 16):
        batch = [request(i) for i in range(start, start+16)]
        for msg in batch:
            s.send(msg)
        replies = {}
        for _ in batch:
            data = s.recv(128)
            assert len(data) == 16 and data[:8] not in replies
            replies[data[:8]] = data
        for msg in batch:
            data = replies[msg[:8]]
            record(msg, data)
            if data[8] == 2:
                assert data[9:12] == bytes(3)
                busy += 1
                continue
            count += 1
            assert data == response(msg, count), (data, count)
    assert busy and count+busy == 133
    last = request(134)
    exchange(last, response(last, count+1))
    print(f"PASS burst=128 busy={busy} applied={count+1} recovery=134", flush=True)
    return count+1, busy, copies-1


def main(name):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as tmp:
        tmp.bind(("127.0.0.1", 0))
        port = tmp.getsockname()[1]
    idx = QEMU.index("-nic")
    QEMU[idx:idx+2] = ["-object", f"filter-dump,id=c,netdev=n,file={OUT}/{name}.pcap",
                       "-netdev", f"user,id=n,hostfwd=udp:127.0.0.1:{port}-10.0.2.15:10086",
                       "-device", NIC]
    b = Board(name)
    try:
        b.marker(b"IOT READY udp")
        print("READY", name, flush=True)
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
            s.connect(("127.0.0.1", port))
            s.settimeout(5)
            with (OUT / (name+".frames")).open("w") as trace:
                count, busy, duplicates = exercise(s, trace)
        b.proc.stdin.write(b"\x00")
        b.marker(b"IOT DONE")
        assert b.proc.wait(timeout=10) == SUCCESS
        line = re.search(rb"IOT UDP [ -~]+", b.log).group().decode()
        print(line)
        stats = dict(pair.split("=") for pair in line.split()[2:])
        assert int(stats["applied"]) == count and int(stats["busy"]) == busy
        assert int(stats["dup"]) == duplicates and stats["reject"] == "2"
        assert int(stats["bad"]) >= 8 and stats["peak"] == "4" and stats["txerr"] == "0"
        print("PASS", name, flush=True)
    finally:
        if b.proc.poll() is None:
            if b"IOT READY udp" in b.log:
                try:
                    b.proc.stdin.write(b"\x00")
                    b.marker(b"IOT DONE")
                except (EOFError, BrokenPipeError, TimeoutError):
                    pass
            print(bytes(b.log[-370:]), flush=True)
        if b.proc.poll() is None:
            b.proc.kill()
            b.proc.wait()
        (OUT / (name+".uart")).write_bytes(b.log)


if __name__ == "__main__":
    main(sys.argv[2])
