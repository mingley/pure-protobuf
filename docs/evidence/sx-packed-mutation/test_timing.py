"""Reject invalid schedules and counters before presenting comparisons."""
from pathlib import Path
from tempfile import TemporaryDirectory
import json
import unittest

import timing


class Checks(unittest.TestCase):
    def setUp(self):
        self.directory = TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.path = Path(self.directory.name)
        info = [[3], [0, 0]]
        self.rows = [info]
        for i, order in enumerate(timing.orders):
            for op in timing.ops:
                self.rows.append([i, op, {a: [1, 2, 3, 1, timing.n] for a in order}])
        self.rows.append([[3], [0, 0]])

    def replay(self):
        (self.path / "pairs.jsonl").write_text("\n".join(map(json.dumps, self.rows)))
        return timing.read(self.path)

    def test_complete(self):
        self.assertEqual({op: len(r) for op, r in self.replay().items()},
                         {op: 24 for op in timing.ops})

    def test_missing(self):
        self.rows.pop(-2)
        with self.assertRaises(ValueError):
            self.replay()

    def test_order(self):
        self.rows[1][2] = dict(reversed(list(self.rows[1][2].items())))
        with self.assertRaises(ValueError):
            self.replay()

    def test_bad_clock(self):
        self.rows[1][2]["trial"][0] = True
        with self.assertRaises(ValueError):
            self.replay()

    def test_throttled(self):
        self.rows[-1][1][0] += 1
        with self.assertRaises(ValueError):
            self.replay()


if __name__ == "__main__":
    unittest.main()
