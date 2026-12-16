#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Run one bounded, reproducible trial through the actual UDP execution path."""

import argparse
from contextlib import ExitStack
import hashlib
import heapq
from importlib import metadata
import json
import os
from pathlib import Path
import queue
import selectors
import signal
import socket
import struct
import subprocess
import sys
import threading
import time


LOOPBACK = "127.0.0.1"
CYCLE, CANDIDATE, COMMAND, PROGRESS, CANCEL, CANCEL_ACK, APPLIED, QUERY = range(1, 9)
SCENARIOS = (
    "normal", "inference_stall", "candidate_delay", "policy_restart", "invalidation",
    "lost_cancel_ack", "lost_receipt", "late_action", "arbiter_restart", "cpu_pressure",
)
HERE = Path(__file__).resolve().parent


def packet_kind(packet):
    return packet[1] if len(packet) >= 2 and packet[0] == 2 else None


def action_id(packet):
    epoch, session, observation, sequence, tick, _, index = struct.unpack("<2x5QhB", packet)
    return f"{epoch}:{session}:{observation}:{sequence}:{index}:{tick}"


def proposal_slots(packet):
    """Expand the proposal as sent, before delay or reordering at the relay."""
    header = struct.Struct("<2x5QB")
    if len(packet) < header.size:
        return {}
    epoch, session, observation, sequence, first, count = header.unpack_from(packet)
    if not 1 <= count <= 8 or len(packet) != header.size + 2 * count:
        return {}
    values = struct.unpack_from(f"<{count}h", packet, header.size)
    return {f"{epoch}:{session}:{observation}:{sequence}:{index}:{first + index}": value
            for index, value in enumerate(values)}


def local_socket():
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind((LOOPBACK, 0))
    sock.setblocking(False)
    return sock


def stop(process):
    if process.poll() is not None:
        return
    if os.name == "posix":
        os.killpg(process.pid, signal.SIGTERM)
    else:
        process.terminate()
    try:
        process.wait(timeout=3)
    except subprocess.TimeoutExpired:
        if os.name == "posix":
            os.killpg(process.pid, signal.SIGKILL)
        else:
            process.kill()
        process.wait(timeout=3)


class Replay:
    def __init__(self, args, stack):
        self.args = args
        self.stack = stack
        self.binary = args.binary.resolve(strict=True)
        self.out = args.out.resolve()
        self.out.mkdir(parents=True, exist_ok=False)
        self.events = stack.enter_context((self.out / "driver.jsonl").open("x", encoding="utf-8"))
        self.selector = stack.enter_context(selectors.DefaultSelector())
        self.sockets = {}
        for name in ("cycle", "proposal", "observation"):
            sock = stack.enter_context(local_socket())
            self.selector.register(sock, selectors.EVENT_READ, name)
            self.sockets[name] = sock
        with local_socket() as reserve:
            self.policy_peer = reserve.getsockname()
        self.arbiter_peer = (LOOPBACK, args.cycle_port)
        self.arbiter_proposals = (LOOPBACK, args.proposal_port)
        self.execution_peer = None
        self.session = 1
        self.pending = []
        self.counter = 0
        self.inbox = queue.SimpleQueue()
        self.epoch = None
        self.first_action_ns = None
        self.fault_ns = None
        self.resume_ns = None
        self.confirmed = False
        self.rearm_sent = False
        self.arm_count = 0
        self.ack_dropped = False
        self.dropped_receipt = None
        self.receipt_queried = False
        self.receipt_recovered = False
        self.restart_pending = False
        self.applied_ids = set()
        self.proposed = {}
        self.sent_ids = set()
        self.held_command = None
        self.held_released = False
        self.delayed_candidates = 0
        self.command_count = 0
        self.drop_count = 0
        self.trace_error = None

    def run(self):
        settings = vars(self.args).copy()
        settings["binary"] = str(self.binary)
        settings["out"] = str(self.out)
        settings["guest_cwd"] = str(self.args.guest_cwd) if self.args.guest_cwd else None
        settings["binary_sha256"] = hashlib.sha256(self.binary.read_bytes()).hexdigest()
        if self.args.plant == "mujoco":
            settings["mujoco_version"] = metadata.version("mujoco")
            settings["model_sha256"] = hashlib.sha256((HERE / "pick_place.xml").read_bytes()).hexdigest()
        (self.out / "config.json").write_text(json.dumps(settings, indent=2) + "\n", encoding="utf-8")

        self.arbiter = self.start_arbiter()
        self.policy = self.start_policy()
        environment = os.environ.copy()
        for key in ("ASTER_ARBITER_MUJOCO", "ASTER_ARBITER_PYTHON", "ASTER_ARBITER_SEED",
                    "ASTER_ARBITER_PHYSICS_LOG"):
            environment.pop(key, None)
        if self.args.plant == "mujoco":
            environment.update(
                ASTER_ARBITER_MUJOCO=str(HERE / "mujoco_plant.py"),
                ASTER_ARBITER_PYTHON=sys.executable,
                ASTER_ARBITER_SEED=str(self.args.seed),
                ASTER_ARBITER_PHYSICS_LOG=str(self.out / "physics.jsonl"),
            )
        self.controller = self.process(
            "controller", [self.binary, "controller", self.args.group,
                           self.address("cycle"), self.address("observation")],
            env=environment, capture_trace=True,
        )
        self.await_log(self.controller, "controller.stderr", "starts in backup")
        self.control("mark 0")
        self.control("arm 1")
        started = self.clock()
        end_ns = None
        while end_ns is None or self.clock() < end_ns:
            self.read_trace()
            if self.controller.poll() is not None:
                raise RuntimeError(f"controller exited with {self.controller.returncode}")
            if self.trace_error is not None:
                raise RuntimeError("could not decode the controller trace") from self.trace_error
            if self.first_action_ns is not None:
                end_ns = self.first_action_ns + self.args.duration_ms * 1_000_000
            elif self.clock() - started >= self.args.startup_timeout * 1_000_000_000:
                raise TimeoutError("no action_applied event before the startup deadline")
            if (self.args.scenario not in ("normal", "late_action") and self.fault_ns is None
                and self.fault_due()):
                self.trigger()
            self.recover()
            self.forward_due()
            for key, _ in self.selector.select(.002):
                for _ in range(32):
                    try:
                        packet, peer = key.fileobj.recvfrom(128)
                    except BlockingIOError:
                        break
                    except ConnectionResetError as error:
                        # Winsock reports an ICMP port-unreachable on the next UDP read.
                        # Only the intentionally stopped peer may be absent.
                        restarting = (
                            (self.args.scenario == "policy_restart" and key.data == "observation")
                            or (self.args.scenario == "arbiter_restart" and key.data in ("cycle", "proposal"))
                        )
                        if (getattr(error, "winerror", None) != 10054 or not restarting
                                or not self.restart_pending):
                            raise
                        self.event("restart_peer_unreachable", channel=key.data)
                        continue
                    self.route(key.data, packet, peer)
        self.control("mark 2")
        self.control("quit")
        if self.controller.wait(timeout=5) != 0:
            raise RuntimeError("controller failed during shutdown")
        self.trace_reader.join(timeout=5)
        if self.trace_reader.is_alive():
            raise RuntimeError("controller trace did not finish")
        if self.trace_error is not None:
            raise RuntimeError("could not decode the controller trace") from self.trace_error
        self.read_trace()
        self.check_trial()
        summary = {
            "actions_applied": self.command_count, "trace_drops": self.drop_count,
            "fault_triggered": self.fault_ns is not None, "cancel_confirmed": self.confirmed,
            "rearm_requested": self.rearm_sent, "delayed_candidates": self.delayed_candidates,
            "first_cancel_ack_dropped": self.ack_dropped,
            "dropped_receipt": self.dropped_receipt,
            "receipt_recovered": self.receipt_recovered,
            "held_action_released": self.held_released,
        }
        (self.out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")

    def check_trial(self):
        stderr = (self.out / "controller.stderr").read_text(encoding="utf-8", errors="replace")
        for line in stderr.splitlines():
            if line.startswith("trace records dropped: "):
                self.drop_count = int(line.split(": ", 1)[1])
        if "trace records dropped:" not in stderr or self.drop_count:
            raise RuntimeError("controller trace is incomplete")
        if self.args.plant == "mujoco":
            with (self.out / "physics.jsonl").open(encoding="utf-8") as trace:
                applied = [frame["action_id"] for frame in map(json.loads, trace)
                           if frame.get("mode") == "apply"]
            if len(applied) != len(self.applied_ids) or set(applied) != self.applied_ids:
                raise RuntimeError("plant and execution receipts disagree")
        if self.args.scenario != "normal" and self.fault_ns is None:
            raise RuntimeError("selected fault was never triggered")
        if self.restart_pending:
            raise RuntimeError("restarted peer did not resume traffic")
        if self.args.scenario == "lost_cancel_ack" and not self.ack_dropped:
            raise RuntimeError("selected cancellation acknowledgement was never dropped")
        if self.args.scenario == "lost_receipt" and (
                not self.receipt_recovered or self.dropped_receipt not in self.applied_ids):
            raise RuntimeError("missing applied action or matching receipt after query")
        if self.args.scenario == "candidate_delay" and not self.delayed_candidates:
            raise RuntimeError("selected candidate delay affected no packets")
        if self.args.scenario == "late_action" and self.held_command is not None:
            self.event("held_action_not_released")

    def route(self, name, packet, peer):
        kind = packet_kind(packet)
        if name == "cycle":
            if kind in (COMMAND, APPLIED, QUERY) and len(packet) != struct.calcsize("<2x5QhB"):
                return
            if peer == self.arbiter_peer and kind in (COMMAND, CANCEL_ACK, QUERY):
                if self.args.scenario == "arbiter_restart" and self.arbiter is not None:
                    self.restart_pending = False
                if self.execution_peer is None:
                    return
                if kind in (COMMAND, QUERY):
                    identity = action_id(packet)
                    if kind == COMMAND:
                        position = struct.unpack("<2x5QhB", packet)[-2]
                        if self.proposed.get(identity) != position:
                            raise RuntimeError("command does not match its proposal slot")
                        self.sent_ids.add(identity)
                    self.event("command_sent" if kind == COMMAND else "receipt_query", action_id=identity)
                    if kind == QUERY and identity == self.dropped_receipt:
                        self.receipt_queried = True
                if (kind == CANCEL_ACK and self.args.scenario == "lost_cancel_ack"
                    and self.fault_ns is not None and not self.ack_dropped):
                    self.ack_dropped = True
                    self.event("cancel_ack_dropped")
                    return
                if kind == COMMAND and self.args.scenario == "late_action" and self.fault_ns is None and self.fault_due():
                    self.held_command = packet
                    self.trigger()
                    epoch, session, observation, sequence, tick = struct.unpack_from("<5Q", packet, 2)
                    self.event("held_action_captured", command_epoch=str(epoch), policy_session=str(session),
                               observation_tick=observation, sequence=sequence, scheduled_tick=tick)
                    return
                self.send(name, packet, self.execution_peer)
            elif kind == APPLIED and peer == self.execution_peer:
                identity = action_id(packet)
                if (self.args.scenario == "lost_receipt" and self.fault_ns is not None
                        and self.dropped_receipt is None):
                    self.dropped_receipt = identity
                    self.event("receipt_dropped", action_id=identity)
                    return
                if self.receipt_queried and identity == self.dropped_receipt:
                    self.receipt_recovered = True
                self.event("receipt_forwarded", action_id=identity)
                self.send(name, packet, self.arbiter_peer)
            elif kind in (CYCLE, CANCEL) and self.execution_peer in (None, peer):
                self.execution_peer = peer
                self.send(name, packet, self.arbiter_peer)
        elif name == "observation":
            if peer == self.execution_peer and kind == CYCLE:
                if not (self.args.scenario == "inference_stall" and self.in_fault_window()):
                    self.send(name, packet, self.policy_peer)
            elif peer == self.policy_peer and kind == PROGRESS and self.execution_peer:
                if (self.args.scenario == "policy_restart" and self.session == 2
                        and len(packet) == 34 and struct.unpack_from("<Q", packet, 10)[0] == 2):
                    self.restart_pending = False
                self.delay(name, packet, self.execution_peer, self.args.inference_ms)
        elif kind == CANDIDATE:
            slots = proposal_slots(packet)
            if not slots:
                return
            for identity, value in slots.items():
                if self.proposed.setdefault(identity, value) != value:
                    raise RuntimeError("conflicting values for the same proposal slot")
            self.event("proposal_received", slots=slots)
            delay = self.args.inference_ms
            if self.args.scenario == "candidate_delay" and self.in_fault_window():
                delay += self.args.fault_ms
                self.delayed_candidates += 1
            self.delay(name, packet, self.arbiter_proposals, delay)

    def trigger(self):
        self.fault_ns = self.clock()
        self.resume_ns = self.fault_ns + self.args.fault_ms * 1_000_000
        scenario = self.args.scenario
        self.event("fault_started", scenario=scenario)
        self.control("mark 1")
        if scenario in ("invalidation", "lost_cancel_ack", "late_action", "policy_restart"):
            command = "disturb" if scenario == "invalidation" and self.args.plant == "mujoco" else "invalidate"
            self.control(command)
        if scenario == "policy_restart":
            self.restart_pending = True
            stop(self.policy)
        elif scenario == "arbiter_restart":
            self.restart_pending = True
            stop(self.arbiter)
            self.arbiter = None
        elif scenario == "cpu_pressure":
            self.pressure = self.process(
                "pressure", [sys.executable, "-c",
                             "import os, sys, time\nos.sched_setaffinity(0, {int(sys.argv[1])})\n"
                             "deadline = time.monotonic() + float(sys.argv[2])\n"
                             "while time.monotonic() < deadline:\n    pass\n",
                             str(self.args.pressure_cpu), str(self.args.fault_ms / 1000)],
            )

    def recover(self):
        if self.fault_ns is None or (
            self.args.scenario != "late_action" and self.clock() < self.resume_ns
        ):
            return
        if self.args.scenario == "policy_restart" and self.session == 1:
            self.session = 2
            self.policy = self.start_policy()
        if self.args.scenario == "arbiter_restart" and self.arbiter is None:
            self.arbiter = self.start_arbiter(wait=False)
        if self.confirmed and not self.rearm_sent:
            self.control(f"arm {self.session}")
            self.rearm_sent = True

    def read_trace(self):
        while True:
            try:
                record = self.inbox.get_nowait()
            except queue.Empty:
                return
            event = record["event"]
            if event == "action_applied":
                identity = record["action_id"]
                if identity not in self.sent_ids or self.proposed[identity] != record["position_mm"]:
                    raise RuntimeError("applied action lacks matching command and proposal")
                if record["action_id"] in self.applied_ids:
                    raise RuntimeError("duplicate action application")
                self.applied_ids.add(record["action_id"])
                self.command_count += 1
                if self.first_action_ns is None:
                    self.first_action_ns = self.clock()
            elif event == "cancel_confirmed" and self.fault_ns is not None:
                self.confirmed = True
            elif event == "arm":
                self.arm_count += 1
                if self.arm_count > 1 and self.held_command is not None:
                    self.send("cycle", self.held_command, self.execution_peer)
                    self.held_command = None
                    self.held_released = True
                    self.event("held_action_released")
            elif event == "marker":
                self.event("controller_marker_seen", marker=record["marker"],
                           controller_elapsed_us=record["host_elapsed_us"])

    def start_arbiter(self, wait=True):
        if self.args.deployment == "external":
            return None
        command = self.args.guest_command if self.args.deployment != "host" else [
            self.binary, "arbiter", f"{LOOPBACK}:{self.args.cycle_port}",
            f"{LOOPBACK}:{self.args.proposal_port}",
        ]
        process = self.process("arbiter", command, cwd=self.args.guest_cwd)
        if wait:
            if self.args.deployment == "host":
                self.await_log(process, "arbiter.stderr", "arbiter listening")
            else:
                ready = self.args.guest_ready
                if ready is None:
                    ready = ("waiting for simulated execution cycles" if self.args.deployment == "u1"
                             else "arbiter listening")
                self.await_log(process, "arbiter.stdout", ready)
        return process

    def start_policy(self):
        env = os.environ.copy()
        env.pop("ASTER_ARBITER_TASK", None)
        if self.args.plant == "mujoco":
            env["ASTER_ARBITER_TASK"] = "pick-place"
        policy_name = f"policy-{self.session}"
        policy = self.process(policy_name, [self.binary, "policy", str(self.session),
                                           f"{LOOPBACK}:{self.policy_peer[1]}",
                                           self.address("proposal")], env=env)
        self.await_log(policy, f"{policy_name}.stderr", "listening on")
        return policy

    def process(self, name, command, env=None, capture_trace=False, cwd=None):
        stderr = self.stack.enter_context((self.out / f"{name}.stderr").open("ab"))
        stdout = (subprocess.PIPE if capture_trace else
                  self.stack.enter_context((self.out / f"{name}.stdout").open("ab")))
        process = subprocess.Popen(
            list(map(str, command)), stdin=subprocess.PIPE if capture_trace else subprocess.DEVNULL,
            stdout=stdout, stderr=stderr, env=env, cwd=cwd,
            start_new_session=os.name == "posix",
        )
        self.stack.callback(stop, process)
        if capture_trace:
            self.trace_reader = threading.Thread(target=self.capture_trace, args=(process.stdout,), daemon=True)
            self.trace_reader.start()
        return process

    def capture_trace(self, pipe):
        try:
            with pipe, (self.out / "controller.jsonl").open("xb") as output:
                for line in pipe:
                    output.write(line)
                    self.inbox.put(json.loads(line))
        except (OSError, ValueError) as error:
            self.trace_error = error

    def await_log(self, process, filename, marker):
        deadline = time.monotonic() + self.args.startup_timeout
        while time.monotonic() < deadline:
            if process.poll() is not None:
                raise RuntimeError(f"child exited before {marker}; see {filename}")
            if marker in (self.out / filename).read_text(encoding="utf-8", errors="replace"):
                return
            time.sleep(.02)
        raise TimeoutError(f"did not see {marker} in {filename}")

    def control(self, line):
        self.event("controller_input_sent", line=line)
        self.controller.stdin.write((line + "\n").encode("ascii"))
        self.controller.stdin.flush()

    def event(self, name, **fields):
        self.events.write(json.dumps({"event": name, "monotonic_ns": self.clock(), **fields}) + "\n")
        self.events.flush()

    @staticmethod
    def clock():
        return time.monotonic_ns()

    def fault_due(self):
        return (self.first_action_ns is not None
                and self.clock() >= self.first_action_ns + self.args.fault_after_ms * 1_000_000)

    def in_fault_window(self):
        return self.fault_ns is not None and self.clock() < self.resume_ns

    def address(self, name):
        host, port = self.sockets[name].getsockname()
        return f"{host}:{port}"

    def send(self, name, packet, peer):
        try:
            self.sockets[name].sendto(packet, peer)
        except BlockingIOError:
            self.event("proxy_send_dropped", channel=name)

    def delay(self, name, packet, peer, milliseconds):
        if milliseconds == 0:
            self.send(name, packet, peer)
            return
        if len(self.pending) >= 256:
            raise RuntimeError("proxy delay queue exceeded its capacity")
        self.counter += 1
        heapq.heappush(self.pending, (self.clock() + milliseconds * 1_000_000,
                                      self.counter, name, packet, peer))

    def forward_due(self):
        now = self.clock()
        while self.pending and self.pending[0][0] <= now:
            _, _, name, packet, peer = heapq.heappop(self.pending)
            self.send(name, packet, peer)


def command_list(value):
    try:
        command = json.loads(value)
    except json.JSONDecodeError as error:
        raise argparse.ArgumentTypeError(str(error)) from error
    if not isinstance(command, list) or not command or not all(isinstance(arg, str) and arg for arg in command):
        raise argparse.ArgumentTypeError("expected a JSON array of nonempty command arguments")
    return command


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="new directory for this trial")
    parser.add_argument("--group", choices=("l0+", "l1"), required=True)
    parser.add_argument("--deployment", choices=("host", "g1", "u1", "external"), default="host")
    parser.add_argument("--guest-command", type=command_list)
    parser.add_argument("--guest-cwd", type=Path)
    parser.add_argument("--guest-ready")
    parser.add_argument("--plant", choices=("scalar", "mujoco"), default="scalar")
    parser.add_argument("--scenario", choices=SCENARIOS, required=True)
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--duration-ms", type=int, default=12000)
    parser.add_argument("--fault-after-ms", type=int, default=6000)
    parser.add_argument("--fault-ms", type=int, default=300)
    parser.add_argument("--inference-ms", type=int, default=0,
                        help="extra delay on both policy outputs, in ms (default: 0 for bring-up)")
    parser.add_argument("--startup-timeout", type=int, default=120)
    parser.add_argument("--cycle-port", type=int, default=18090)
    parser.add_argument("--proposal-port", type=int, default=18091)
    parser.add_argument("--pressure-cpu", type=int)
    args = parser.parse_args()
    if (args.deployment in ("g1", "u1")) != (args.guest_command is not None):
        parser.error("managed guest deployments require --guest-command")
    if args.guest_cwd is not None:
        if args.guest_command is None or not args.guest_cwd.is_dir():
            parser.error("--guest-cwd is a directory for managed guest commands")
        args.guest_cwd = args.guest_cwd.resolve()
    if args.scenario == "arbiter_restart" and args.deployment == "external":
        parser.error("arbiter restart needs a process managed by the replay driver")
    if args.scenario == "cpu_pressure" and (
        not hasattr(os, "sched_getaffinity") or args.pressure_cpu not in os.sched_getaffinity(0)
    ):
        parser.error("CPU pressure requires an allowed Linux --pressure-cpu")
    if args.inference_ms < 0 or args.fault_after_ms < 0 or min(args.duration_ms, args.fault_ms, args.startup_timeout) <= 0:
        parser.error("invalid duration")
    if args.scenario != "normal" and args.fault_after_ms + args.fault_ms >= args.duration_ms:
        parser.error("duration must leave time for fault and recovery")
    if args.cycle_port == args.proposal_port or not all(
        1 <= port <= 65535 for port in (args.cycle_port, args.proposal_port)
    ):
        parser.error("invalid UDP port configuration")
    with ExitStack() as stack:
        Replay(args, stack).run()


if __name__ == "__main__":
    main()
