"""Verify the saved comparisons and the public counts for these two captures."""
from collections import Counter
from itertools import pairwise
from pathlib import Path
from runpy import run_path
import unittest

HERE = Path(__file__).resolve().parent
study = run_path(str(HERE / "compare.py"))


class Comparison(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rows, cls.memory = study["checked"](HERE)
        cls.equal, _ = study["checked"](HERE, True)

    def test_schedule(self):
        orders = study["ORDERS"]
        for position in zip(*orders, strict=True):
            self.assertCountEqual(position, "abcd")
        self.assertEqual(Counter(pair for seq in orders for pair in pairwise(seq)),
                         Counter((x, y) for x in "abcd" for y in "abcd" if x != y))

    def test_allocation_changes(self):
        changes = 0
        for c in study["CASES"]:
            earlier, current = self.memory[c, "base"], self.memory[c, "fast"]
            source, (words, runs), _ = c
            if source == "shared" and 4 * words // runs >= 32768 and runs < 4:
                self.assertLess(current[1], earlier[1])
                changes += 1
            else:
                self.assertEqual(current, earlier)
            for old, new in zip(earlier, current, strict=True):
                self.assertLessEqual(new, old)
        self.assertEqual(changes, 20)

    def test_every_pair(self):
        for metric, counts in enumerate(([80, 77, 75], [80, 76, 74])):
            floors = []
            for c in study["CASES"]:
                pairs = [(p[metric], f[metric]) for rows in (self.rows, self.equal)
                         for p, f in zip(rows[c, "prost"], rows[c, "fast"], strict=True)]
                self.assertEqual(len(pairs), 16)
                floors.append(min(p / f for p, f in pairs))
            self.assertEqual([sum(x >= t for x in floors) for t in (1.5, 2, 3)], counts)

    def test_throttling(self):
        def counters(file):
            return {k: v for k, v in (s.split() for s in file.read_text().splitlines())
                    if k in ("nr_throttled", "throttled_usec")}
        for suffix in ("", "-equal"):
            before = counters(HERE / ("pre" + suffix))
            self.assertEqual(len(before), 2)
            self.assertEqual(before, counters(HERE / ("post" + suffix)))


if __name__ == "__main__":
    unittest.main()
