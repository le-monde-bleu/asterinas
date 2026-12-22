# SPDX-License-Identifier: MPL-2.0
"""Compare deterministic UART and UDP fields across builds."""
import csv, json, re
from collections import Counter


def data(folder, key):
    return json.loads((folder / (key + ".json")).read_text())


def signals(d, abort):
    log = (d / "run.uart").read_bytes().decode(errors="replace")
    if abort:
        assert (
            "IOT DONE" not in log
            and "M5 INJECT next allocation" in log
            and "Heap allocation error" in log
        )
        return [(d / "exit.txt").read_text()]
    assert (
        "IOT DONE" in log
        and "panicked" not in log
        and "Heap allocation error" not in log
    )
    pattern = r"EXT OUTPUT \[[^\]]*\]|M4 order=\d+|M6 dispatch=\d+ failed=\d+ trace=\d+|IOT FRAMES free=\d+|IOT DATAGRAM handled=\d+ busy=\d+"
    fields = re.findall(pattern, log)
    assert fields
    if "udp" in d.name:
        with (d / "packets.csv").open() as f:
            packets = list(csv.DictReader(f))
        assert len(packets) == 74
        fields.append(
            Counter(
                tuple(p[k] for k in ("device", "sequence", "reading", "status", "lane"))
                for p in packets
            )
        )
        if d.name == "udp-workers":
            peers = data(d, "peers")
            assert len(peers) == 4
            # flow_udp.rs encodes saturated wait ticks at offsets 10..12.
            # The two client ports are ephemeral but must remain distinct.
            assert peers[0][0] == peers[2][0] != peers[1][0] == peers[3][0]
            normalized = []
            for _, request, reply in peers:
                req, res = bytes.fromhex(request), bytes.fromhex(reply)
                assert len(req) == 12 and len(res) == 16
                assert req[:8] == res[:8] and req[8:] == res[12:]
                normalized.append((req, res[:10], res[12:]))
            fields.append(normalized)
    return fields
