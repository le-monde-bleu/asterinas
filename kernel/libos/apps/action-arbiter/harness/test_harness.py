# SPDX-License-Identifier: MPL-2.0
"""Functional checks that do not start a guest or run a timing experiment."""

import argparse
import struct
from pathlib import Path
import tempfile
import unittest

import g1
from replay import APPLIED, CANCEL, CANDIDATE, COMMAND, QUERY, action_id, packet_kind, command_list, proposal_slots


class HarnessTest(unittest.TestCase):
    def test_g1_uses_explicit_kvm_and_matching_virtio_ports(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            for name in ("root.qcow2", "seed.img", "OVMF.fd"):
                (work / name).touch()
            command = g1.qemu_command(argparse.Namespace(
                work_dir=work, ovmf=work / "OVMF.fd", accel="kvm", cycle_port=18090,
                proposal_port=18091,
            ))
        self.assertEqual(command[command.index("-accel") + 1], "kvm")
        self.assertIn("virtio-net-pci,netdev=net0,disable-legacy=on", command)
        self.assertIn(
            "user,id=net0,hostfwd=udp:127.0.0.1:18090-:8000,"
            "hostfwd=udp:127.0.0.1:18091-:8001", command,
        )

    def test_replay_requires_argument_vector_and_recognizes_wire_version(self):
        self.assertEqual(command_list('["qemu", "-S"]'), ["qemu", "-S"])
        with self.assertRaises(argparse.ArgumentTypeError):
            command_list('"qemu -S"')
        self.assertEqual(packet_kind(bytes((2, CANCEL))), CANCEL)
        self.assertIsNone(packet_kind(bytes((1, CANCEL))))

    def test_receipt_matches_command_identity_including_offset(self):
        proposal = struct.pack("<BB5QB3h", 2, CANDIDATE, 11, 2, 19, 3, 21, 3, -10, -10, -10)
        slots = proposal_slots(proposal)
        self.assertEqual(len(slots), 3)
        self.assertFalse(proposal_slots(proposal[:-1]))
        for kind in (COMMAND, APPLIED, QUERY):
            packet = struct.pack("<BB5QhB", 2, kind, 11, 2, 19, 3, 23, -10, 2)
            self.assertEqual(action_id(packet), "11:2:19:3:2:23")
            self.assertEqual(slots[action_id(packet)], -10)

    def test_mujoco_grips_transports_releases_and_holds(self):
        try:
            from mujoco_plant import Plant
        except ModuleNotFoundError as error:
            if error.name == "mujoco":
                self.skipTest("install the pinned MuJoCo requirements")
            raise
        plant = Plant(seed=0)
        for tick in range(1, 501):
            frame = plant.step(tick, "apply", (tick * 2) % 1000)
        self.assertEqual(frame["placements"], 2)
        self.assertEqual(frame["drops_outside_zones"], 0)
        for tick in range(501, 526):
            frame = plant.step(tick, "backup")
        self.assertEqual(frame["mode"], "backup")
        self.assertTrue(frame["arm_settled"])
        plant.disturb()
        self.assertGreater(plant.snapshot("physics_disturbance")["block_xyz_m"][1], -.08)


if __name__ == "__main__":
    unittest.main()
