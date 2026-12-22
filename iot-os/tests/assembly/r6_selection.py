# SPDX-License-Identifier: MPL-2.0
"""Selection invariants independent of archived output."""
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from unittest.mock import patch
import unittest

root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
import critical, memory, flow
from assembler.modules import Selection


class Tests(unittest.TestCase):
    def test_retired(self):
        for provider in (critical, memory, flow):
            self.assertFalse(hasattr(provider, "select"))
        self.assertFalse((root / "tools/shadow.py").exists())
        self.assertNotIn("shadow", sys.modules)

    def test_graph(self):
        s = Selection({"modules": {"executor": "flow.event"}}, root, None)
        s.pick("executor")
        edge = {"module.executor": ["ext-flow-event"]}
        s.verify(edge, "event")
        s.verify({}, "thread")
        for graph in (
            {},
            dict(edge, **{"module.pool": []}),
            {"module.executor": ["ext-flow-basic"]},
        ):
            with self.assertRaises(ValueError):
                s.verify(graph, "event")
        with self.assertRaises(ValueError):
            s.pick("executor")

    def test_snapshot(self):
        with TemporaryDirectory() as d:
            app = Path(d) / "app"
            path = Path(d) / "deploy/review.json"
            path.parent.mkdir()
            path.write_text('{"version":1,"targets":["x86_64"]}')
            doc = {"system": {"platform": "x86_64"}}
            s = Selection(doc, app, path)
            first = s.deployment("mem")
            path.write_text('{"version":1,"targets":[]}')
            with patch.object(Path, "read_text", side_effect=AssertionError):
                self.assertIs(first[1], s.deployment("rt")[1])
            with self.assertRaisesRegex(ValueError, "target"):
                Selection(doc, app, path).deployment("rt")
            with self.assertRaisesRegex(ValueError, "external memory"):
                Selection(doc, path.parent, path).deployment("mem")


if __name__ == "__main__":
    unittest.main()
