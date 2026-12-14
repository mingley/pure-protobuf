"""Reject incomplete or mismatched comparisons before printing ratios."""
from copy import deepcopy
import unittest

import report


class ResultsTest(unittest.TestCase):
    def setUp(self):
        self.screen = report.read(report.HERE, "screen.json")
        self.times = report.read(report.HERE, "times.json")

    def test_saved_runs_match(self):
        report.check(self.screen, self.times)
        report.check(self.screen, report.read(report.HERE, "repeat.json"))

    def test_wrong_build_or_population(self):
        for name in ("binary", "block", "tail"):
            times = deepcopy(self.times)
            if name == "binary":
                times["sha256"]["cap/field.time"] = times["sha256"]["current/field.time"]
            if name == "block":
                times["rows"][1] = times["rows"][0]
            if name == "tail":
                times["tails"][0][3].pop()
            with self.subTest(name=name), self.assertRaises(ValueError):
                report.check(self.screen, times)

    def test_duplicate_case_masks_missing_control(self):
        self.screen["rows"][0] = self.screen["rows"][1]
        with self.assertRaises(ValueError):
            report.check(self.screen, self.times)


if __name__ == "__main__":
    unittest.main()
