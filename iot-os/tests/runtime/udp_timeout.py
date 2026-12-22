# SPDX-License-Identifier: MPL-2.0
"""Keep the evidence for a lost reply. Do not resend a timed request."""
import json
from pathlib import Path
import sys
import tempfile
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import m2_public

assert __debug__
with tempfile.TemporaryDirectory() as tmp, patch.object(
    m2_public.socket, "socket"
) as sock:
    peer = sock.return_value.__enter__.return_value
    peer.recv.side_effect = TimeoutError()
    peer.gettimeout.return_value = 6
    folder = Path(tmp)
    try:
        m2_public.udp(10086, folder, "aarch64", {"requests": [[0, 1, 95, 1]]})
    except TimeoutError:
        evidence = json.loads((folder / "timeout.json").read_text())
        assert evidence["completed"] == 0
        assert evidence["unanswered"] == ["4757000100000001"]
        assert peer.send.call_count == peer.recv.call_count == 1
        peer.settimeout.assert_called_once_with(6)
    else:
        raise AssertionError("missing timeout")
print("PASS lost reply preserved without retransmission")
