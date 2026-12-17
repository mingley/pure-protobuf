"""Check CL-09p boundaries and all previously validated windows."""
from collections import Counter
import unittest

from lag import FIELDS, STEP, classify, replay


class Lag(unittest.TestCase):
    def test_replay(self):
        rows = list(replay())
        self.assertEqual(len(rows), 21)
        for label, target, long in (
            ("block", [45, 22651, 2336, 1468, 62887, 613, 60794], [641, 1319, 155, 0]),
            ("phase", [0, 47695, 3719, 660, 66184, 1742, 64129], [682, 530, 135, 0]),
        ):
            counts, ticks = Counter(), Counter()
            for capture, _, _, c, t in rows:
                if capture == label:
                    self.assertGreaterEqual(c["gap_200us"], 2999)
                    self.assertLessEqual(c["gap_200us"], c["handoff"])
                    counts.update(c)
                    ticks.update(t)
            self.assertEqual([counts[k] for k in (*FIELDS, "gap_200us")], target)
            self.assertEqual([ticks[k] for k in FIELDS[2:]], long)

    def test_warmup_and_rejection(self):
        # A rejected attempt cannot erase an earlier outstanding admission.
        samples = [(0, 2 * STEP), (0, -1), (0, 11), (1, STEP)]
        counts, ticks = classify(samples, 100, 1)
        self.assertEqual(counts, dict(rejected=1, outstanding=1, handoff=1, gap_200us=1))
        self.assertEqual(ticks, dict(handoff=1))

    def test_fractional_budget_and_precedence(self):
        # At a 10.9 ns budget, eligibility ends after 10 whole ns.
        samples = [(0, 10), (10, 20), (10, 21), (0, STEP + 2), (11, 23)]
        counts, ticks = classify(samples, 109, 0)
        self.assertEqual(counts, dict(on_time=1, combined=1, handoff=2, gap_200us=2,
                                      late_submit=1))
        self.assertEqual(ticks, dict(handoff=1))

    def test_gap_boundary(self):
        for prev, included in ((50_000, 1), (50_001, 0)):
            counts, _ = classify([(0, prev), (1, 12)], 100, 1)
            self.assertEqual(counts["gap_200us"], included)

    def test_bad_order(self):
        with self.assertRaisesRegex(ValueError, "reversed admissions"):
            classify([(0, STEP + 1), (0, 0)], 100, 1)
        with self.assertRaisesRegex(ValueError, "invalid handoff"):
            classify([(5, 4)], 100, 0)


if __name__ == "__main__":
    unittest.main()
