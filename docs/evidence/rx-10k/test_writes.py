"""Run from the repository root with python3 -B docs/evidence/rx-10k/test_writes.py."""
from contextlib import redirect_stdout
import errno
import gzip
from io import StringIO
import json
import lzma
from pathlib import Path
import unittest

import control
import report

HERE = Path(__file__).parent


class SocketWrites(unittest.TestCase):
    def test_span_recovery(self):
        frames = [[1, 6, 0, 0], [1, 0, 1, 5], [3, 0, 1, 4]]
        calls = [
            [1, 2, 0, 15, 3, 8, 0, 1, 0],
            [2, 3, 3, 12, -1, 8, errno.EAGAIN, 3, 0],
            [4, 5, 3, 12, 8, 8, 0, 4, 0],
            [6, 7, 11, 22, 22, 8, 0, 2, 3],
        ]
        self.assertEqual(report.partition(calls, frames, 33), [
            [(0, 0, 3)], [], [(0, 3, 8)], [(0, 11, 4), (1, 0, 9), (2, 0, 9)],
        ])
        for i, field, bad in ((0, 8, 1), (1, 6, 0), (2, 2, 4), (3, 4, 21)):
            rows = [row.copy() for row in calls]
            rows[i][field] = bad
            with self.subTest(i=i), self.assertRaises(ValueError):
                report.partition(rows, frames, 33)

    def test_archives(self):
        with redirect_stdout(StringIO()):
            control.report(HERE / "aa.json.gz")
            control.c.report(HERE / "paired.json.gz")
            report.report(HERE / "writes.json.xz")
            report.report(HERE / "large.json.xz")
        with gzip.open(HERE / "aa.json.gz", "rt") as f:
            stock = json.load(f)
        with gzip.open(HERE / "paired.json.gz", "rt") as f:
            pairs = json.load(f)
        with gzip.open(HERE / "mixed.json.gz", "rt") as f:
            mixed = json.load(f)
        self.assertEqual(set(mixed), {"base", "trial"})
        for arm, item in mixed.items():
            self.assertEqual(pairs["sha256"][arm], item["sha256"])
            results = item["results"]
            self.assertTrue(results["per_endpoint"]["post_drain_probe_success"])
            self.assertEqual(results["small_calls_while_bulk_in_flight"], 74)
            for workload in results["per_workload_class"].values():
                self.assertGreater(workload["offered_calls"], 0)
                self.assertEqual(workload["offered_calls"], workload["successful_calls"])
        self.assertFalse(pairs["primary"])
        self.assertEqual(stock["sha256"], pairs["sha256"]["base"])
        self.assertEqual(stock["cpus"], pairs["cpus"])
        self.assertEqual(stock["start"]["nr_throttled"], stock["end"]["nr_throttled"])
        self.assertEqual(pairs["start"]["nr_throttled"], pairs["end"]["nr_throttled"])
        observers = set()
        builds = set()
        for label in ("writes", "large"):
            with lzma.open(HERE / (label + ".json.xz"), "rt") as f:
                trace = json.load(f)
            self.assertEqual(stock["sha256"], trace["hashes"][0])
            self.assertEqual(stock["cpus"], trace["cpus"])
            self.assertEqual(trace["start"]["nr_throttled"], trace["end"]["nr_throttled"])
            observers.add(trace["hashes"][2])
            builds.add(trace["hashes"][1])
        self.assertEqual(len(observers), 1)
        self.assertEqual(len(builds), 2)

    def test_inconsistent_measurements(self):
        with lzma.open(HERE / "writes.json.xz", "rt") as f:
            raw = json.load(f)["rows"][0]["raw"]
        for key, i, field in (("calls", 0, 5), ("polls", 0, 14), ("streams", 0, 14), ("frames", 0, 1)):
            row = raw[key][i]
            original = row[field]
            row[field] = 0
            with self.subTest(key=key), self.assertRaises(ValueError):
                report.analyze(raw)
            row[field] = original
        raw["grants"].pop()
        with self.assertRaises(ValueError):
            report.analyze(raw)


if __name__ == "__main__":
    unittest.main()
