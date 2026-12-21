# SPDX-License-Identifier: MPL-2.0
"""Model S7's two ARP retries, delayed replies and a same-sequence conflict."""
import io
import sys

if len(sys.argv) < 2:
    sys.argv.append(".")  # board.OUT is unused by the socket substitute.
import udp


class ConflictReached(Exception):
    pass


class Delayed:
    def __init__(self):
        self.sent = self.received = 0

    def settimeout(self, seconds):
        self.timeout = seconds

    def send(self, packet):
        if packet == udp.request(1, 4, 0):
            assert self.sent == self.received == 4
            raise ConflictReached
        assert packet == udp.request(1, 3, 20)
        self.sent += 1

    def recv(self, limit):
        if self.sent < 3 or (self.received == 2 and self.timeout < 0.5):
            raise TimeoutError
        self.received += 1
        assert self.received <= self.sent
        return udp.response(udp.request(1, 3, 20), 1, 5)


assert __debug__
trace = io.StringIO()
try:
    udp.exercise(Delayed(), trace)
except ConflictReached:
    assert len(trace.getvalue().splitlines()) == 4
    print("PASS S7 all four validated replies precede conflict")
else:
    raise AssertionError("conflict not exercised")
