"""Run with python3 -B from the repository root. No binaries are executed."""
from contextlib import redirect_stdout
from io import StringIO
import json
from pathlib import Path
import unittest

import allocation as report


class AllocationReplay(unittest.TestCase):
    def setUp(self):
        self.stacks = json.loads((report.PROFILE / "fast.json").read_text())
        self.stats = report.stats(report.PROFILE / "fast.jsonl")

    def partition(self, name):
        return report.partition(self.stacks[name], self.stats[name])

    def test_128_more_nonempty_values(self):
        a, b = self.partition("unique1024"), self.partition("split1024")
        self.assertEqual(a, self.partition("pairs1024"))
        self.assertEqual([x - y for x, y in zip(a, b, strict=True)],
                         [22917, 9216, 5, 14208, 0, 512, 3584, 50442])
        self.assertEqual(self.partition("labels16")[:3], (0, 0, 17556.75))

    def test_reject_inconsistent_inclusive_subtree(self):
        entries = self.stacks["unique1024"]
        child = next(e for e in entries if e[1] == "malloc")
        child[2] = entries[child[0]][2] + 1
        with self.assertRaises(ValueError):
            self.partition("unique1024")

    def test_cpu_uses_per_pair_threshold_and_batch_size(self):
        rows = [dict(case="test", n=2, fast=[512], upb=[c]) for c in (512, 768)]
        output = StringIO()
        with redirect_stdout(output):
            report.timing_row("test", "example", rows)
        self.assertEqual(output.getvalue().strip(),
                         "| test | example | 1.0 | 1.2 | 1.250× | 0.8 | 16.7% | 1/2 |")

    def test_saved_tables(self):
        output = StringIO()
        with redirect_stdout(output):
            report.instructions()
            report.cpu()
        self.assertEqual(output.getvalue(), Path(__file__).with_name("allocation.md").read_text())


if __name__ == "__main__":
    unittest.main()
