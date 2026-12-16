"""Offline negative controls and concurrency cases for the wake trace."""
from collections import Counter
import json
import lzma
from pathlib import Path
import unittest

from report import analyze, intervals, validate


class WakeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with lzma.open(Path(__file__).with_name("wakes.json.xz"), "rt") as f:
            cls.data = json.load(f)
        cls.raw = next(r["raw"] for r in cls.data["rows"]
                       if "raw" in r and any(s[26] for s in r["raw"]["streams"]))
        cls.i = next(i for i, s in enumerate(cls.raw["streams"]) if s[26])

    def test_replay(self):
        counts, samples, _ = validate(self.data)
        for case, c in counts.items():
            self.assertEqual(c["no_budget"], len(samples[case]) + c["overlap"] + c["duplicate"])
            for row in samples[case]:
                self.assertEqual(row["wait"], sum(row[k] for k in ("defer", "issue", "queue", "resume")))

    def test_requires_complete_chain(self):
        for marker in (15, 18, 19, 20, 22, 23, 24, 25, 26, 27, 29, 31, 32, 33):
            with self.subTest(marker=marker):
                streams = self.raw["streams"][:]
                s = streams[self.i] = streams[self.i][:]
                s[marker] = 0
                if marker == 20:
                    s[21] = 0
                with self.assertRaises(ValueError):
                    analyze({**self.raw, "streams": streams})

    def test_matching(self):
        with self.assertRaises(ValueError):
            analyze({**self.raw, "grants": self.raw["grants"][1:]})
        with self.assertRaises(ValueError):
            validate({**self.data, "rows": self.data["rows"][::-1]})
        polls = self.raw["polls"][:]
        j = next(i for i, p in enumerate(polls) if p[12])
        p = polls[j] = polls[j][:]
        p[12] -= 1
        with self.assertRaisesRegex(ValueError, "per-poll handlers"):
            analyze({**self.raw, "polls": polls})

    def test_dequeue_can_overlap_notification(self):
        s = self.raw["streams"][self.i][:]
        s[27] = s[29] = s[23] = s[33] + 1
        s[30] = s[34] = 0
        counts = Counter()
        intervals(s, [], counts)
        self.assertEqual(counts["repoll_before_return"], 1)
        self.assertEqual(counts["no_callback"], 1)
        s[31] = s[26] - 1
        with self.assertRaisesRegex(ValueError, "dequeue order"):
            intervals(s, [], Counter())

    def test_duplicate_does_not_own_queue_entry(self):
        s = self.raw["streams"][self.i][:]
        s[28] = s[25]
        s[26] = 0
        with self.assertRaisesRegex(ValueError, "duplicate attribution"):
            intervals(s, [], Counter())
        s[27] = s[29] = s[30] = s[31] = s[34] = 0
        counts = Counter()
        self.assertIsNone(intervals(s, [], counts))
        self.assertEqual(counts["duplicate"], 1)


if __name__ == "__main__":
    unittest.main()
