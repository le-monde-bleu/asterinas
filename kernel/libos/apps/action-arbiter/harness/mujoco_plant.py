#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Fixed-step, headless pick-and-place plant for the shared execution endpoint."""

import argparse
import json
import math
from pathlib import Path
import random
import sys

import mujoco
import numpy as np


SOURCE = (.30, -.10)
DESTINATION = (.30, .12)
OPEN = .025
HIGH = .15
LOW = .068
STEPS_PER_TICK = 10
JOINTS = ("shoulder", "elbow", "lift", "wrist", "left_slide", "right_slide")
WAYPOINTS = (
    (0, 0, HIGH, OPEN), (65, 0, HIGH, OPEN), (140, 0, LOW, OPEN),
    (190, 0, LOW, 0), (240, 0, LOW, 0), (325, 0, HIGH, 0),
    (420, 1, HIGH, 0), (505, 1, LOW, 0), (565, 1, LOW, OPEN),
    (635, 1, LOW, OPEN), (710, 1, HIGH, OPEN), (1000, 1, HIGH, OPEN),
)


def joint_target(phase):
    """Map the scalar wire command onto a fixed, two-way SCARA trajectory."""
    outbound = phase < 500
    leg = (phase if outbound else phase - 500) * 2
    start, end = (SOURCE, DESTINATION) if outbound else (DESTINATION, SOURCE)
    for left, right in zip(WAYPOINTS, WAYPOINTS[1:]):
        if leg <= right[0]:
            fraction = (leg - left[0]) / (right[0] - left[0])
            fraction = fraction * fraction * (3 - 2 * fraction)
            path, height, fingers = (
                a + (b - a) * fraction for a, b in zip(left[1:], right[1:])
            )
            break
    x, y = (a + (b - a) * path for a, b in zip(start, end))
    cosine = (x*x + y*y - .25**2 - .22**2) / (2 * .25 * .22)
    elbow = math.acos(max(-1, min(1, cosine)))
    shoulder = math.atan2(y, x) - math.atan2(.22 * math.sin(elbow), .25 + .22 * cosine)
    return (shoulder, elbow, height - .24, -shoulder - elbow, fingers, fingers)


class Plant:
    def __init__(self, seed):
        self.model = mujoco.MjModel.from_xml_path(str(Path(__file__).with_name("pick_place.xml")))
        self.data = mujoco.MjData(self.model)
        self.arm_qpos = [self.model.joint(name).qposadr.item() for name in JOINTS]
        self.arm_dofs = [self.model.joint(name).dofadr.item() for name in JOINTS]
        joint = self.model.joint("block_pose")
        self.block_qpos = joint.qposadr.item()
        self.block_dof = joint.dofadr.item()
        self.block_geom = self.model.geom("block_geom").id
        self.pads = {self.model.geom(name).id for name in ("left_pad", "right_pad")}
        self.data.ctrl[:] = joint_target(0)
        self.data.qpos[self.arm_qpos] = self.data.ctrl
        randomizer = random.Random(seed)
        self.data.qpos[self.block_qpos:self.block_qpos + 2] += [
            randomizer.uniform(-.002, .002), randomizer.uniform(-.002, .002),
        ]
        mujoco.mj_forward(self.model, self.data)
        self.backup = False
        self.tick = 0
        self.zone = "source"
        self.stable_ticks = 0
        self.placements = 0
        self.lifted = False
        self.drops = 0

    def disturb(self):
        self.data.qpos[self.block_qpos + 1] += .026
        self.data.qvel[self.block_dof:self.block_dof + 6] = 0
        mujoco.mj_forward(self.model, self.data)

    def step(self, tick, mode, phase=None):
        if tick <= self.tick or mode not in ("apply", "hold", "backup"):
            raise ValueError("invalid plant step")
        if mode == "apply":
            if phase is None or not 0 <= phase < 1000:
                raise ValueError("pick-and-place phase must be in [0, 999]")
            self.data.ctrl[:] = joint_target(phase)
        if mode == "backup" and not self.backup:
            # In backup, use the current arm position and retain the grip request.
            self.data.ctrl[:4] = self.data.qpos[self.arm_qpos[:4]]
        self.backup = mode == "backup"
        executed_ticks = tick - self.tick
        self.tick = tick
        mujoco.mj_step(self.model, self.data, nstep=STEPS_PER_TICK)
        frame = self.snapshot("physics_step")
        frame["mode"] = mode
        frame["skipped_ticks"] = executed_ticks - 1
        return frame

    def snapshot(self, event):
        block = self.data.qpos[self.block_qpos:self.block_qpos + 3]
        velocity = self.data.qvel[self.block_dof:self.block_dof + 6]
        contacts = set()
        for contact in self.data.contact:
            first, second = contact.geom
            if first == self.block_geom:
                contacts.add(second)
            elif second == self.block_geom:
                contacts.add(first)
        gripping = bool(contacts & self.pads)
        zone = next((name for name, site in (("source", SOURCE), ("destination", DESTINATION))
                     if math.dist(block[:2], site) < .030), None)
        if event == "physics_step":
            self.lifted |= block[2] > .07
            if block[2] < .027 and not gripping:
                if self.lifted and zone is None:
                    self.drops += 1
                self.lifted = False
            stable = (zone is not None and zone != self.zone and block[2] < .027
                      and not gripping and np.linalg.norm(velocity) < .07)
            self.stable_ticks = self.stable_ticks + 1 if stable else 0
            if self.stable_ticks == 6:
                self.zone = zone
                self.placements += 1
                self.stable_ticks = 0
        return {
            "event": event, "tick": self.tick, "sim_time_s": self.data.time,
            "block_xyz_m": block.tolist(), "arm_qpos": self.data.qpos[self.arm_qpos].tolist(),
            "block_gripper_contact": gripping,
            "arm_settled": bool(np.max(np.abs(self.data.qvel[self.arm_dofs])) < .03),
            "placements": self.placements, "drops_outside_zones": self.drops,
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", type=int, required=True)
    parser.add_argument("--trace", type=Path, required=True)
    args = parser.parse_args()
    plant = Plant(args.seed)
    with args.trace.open("x", encoding="utf-8", buffering=1) as trace:
        print("READY", flush=True)
        for line in sys.stdin:
            parts = line.split()
            reply = "OK"
            if parts == ["disturb"]:
                plant.disturb()
                frame = plant.snapshot("physics_disturbance")
            else:
                tick, mode, *payload = parts
                if mode == "apply":
                    phase, action_id = payload
                    identity = action_id.split(":")
                    if len(identity) != 6 or not all(s.isdecimal() for s in identity) or identity[-1] != tick:
                        raise ValueError("invalid action identity")
                    frame = plant.step(int(tick), mode, int(phase))
                    frame["action_id"] = action_id
                    reply = f"OK {action_id}"
                else:
                    frame = plant.step(int(tick), mode)
            trace.write(json.dumps(frame, allow_nan=False) + "\n")
            print(reply, flush=True)


if __name__ == "__main__":
    main()
