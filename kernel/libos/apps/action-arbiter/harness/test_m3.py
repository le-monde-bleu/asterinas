# SPDX-License-Identifier: MPL-2.0

import os
import unittest
from pathlib import Path

import m3


class ScheduleTests(unittest.TestCase):
    def test_matrix(self):
        cases = [c for c in m3.cases_b(range(5)) if c.name == "window"]
        self.assertEqual(len(cases) * len(m3.METHODS), 420)
        self.assertEqual(len({(c.cut, c.gap, m3.schedule(c)[0]) for c in cases}), 105)
        self.assertEqual(len([c for c in m3.cases_a() if c.cut == "delayed"]), 7)

    def test_only_paired_blocks_enter_intervals(self):
        records = []
        for seed in range(30):
            for method in m3.METHODS:
                v = seed + int(method == "selective")
                records.append(dict(name="window", cut="accepted", gap=1, seed=seed,
                                    method=method, rate=v, correct=v, longest_hold=v,
                                    first_capped=v, stable_capped=v, watchdog=v))
        first = next(m3.paired(records))
        self.assertEqual((first["low95"], first["high95"]), (1, 1))


@unittest.skipUnless(os.environ.get("M3_BINARY"), "set M3_BINARY to the host m3 executable")
class ProtocolTests(unittest.TestCase):
    def trace(self, case, method="selective"):
        return m3.run(Path(os.environ["M3_BINARY"]), case, method, m3.schedule(case))

    def test_boundaries_and_negative_cases(self):
        for case in m3.cases_a():
            with self.subTest(case=case):
                rows = self.trace(case)
                s = m3.score(case, rows)
                for metric in ("negative_accepted", "duplicate_write", "rollback", "old_authority",
                               "wrong_hold_output", "wrong_action", "false_reject", "duplicate_submit"):
                    self.assertEqual(s[metric], 0, metric)
                self.assertEqual(s["missed"], int(case.cut == "before_send"))
                if case.cut == "authority":
                    self.assertIn(rows[10]["restore"], ("Inactive", "WrongAuthority"))
                if case.name == "stall":
                    self.assertEqual(rows[10]["output"], "progress_timeout")
                if case.name in ("lose_ack", "lose_reply") or case.cut == "committed":
                    self.assertEqual(s["unknown_ack"], 1)
                    self.assertEqual(s["unresolved"], int(case.name == "lose_reply"))

    def test_baselines(self):
        case = m3.Case("uncommitted", "delayed")
        for method in (*m3.METHODS, "resend", "live"):
            rows = self.trace(case, method)
            self.assertEqual(rows[10]["match"], int(method != "cold"))
            self.assertEqual(int(rows[-1]["replayed"]) > 0, method == "replay")
        case = m3.Case("boundary", "after_send")
        self.assertEqual(self.trace(case, "resend")[10]["submit"], "queued|AlreadyQueued")

    def test_endpoint_clock_and_window(self):
        for gap in (0, 1, 2, 3, 12):
            case = m3.Case("window", "committed", gap=gap)
            rows = self.trace(case)
            s = m3.score(case, rows)
            self.assertEqual(s["opportunities"], 50)
            self.assertEqual(s["watchdog"], int(gap >= 3))
            self.assertEqual(s["first_capped"], gap if gap < 3 else 50)
            self.assertEqual(s["stable_capped"], gap if gap < 3 else 50)
            self.assertEqual(s["unresolved"], 0)
            if gap >= 3:
                self.assertEqual(rows[13]["output"], "watchdog")
                self.assertIsNone(s["stable_offset"])

    def test_no_credit_for_holding(self):
        case = m3.Case("revoke", "authority")
        stats = m3.score(case, self.trace(case))
        self.assertEqual(stats["correct_hold"], 50)
        self.assertIsNone(stats["rate"])
        self.assertIsNone(stats["first_capped"])
        self.assertIsNone(stats["stable_capped"])
