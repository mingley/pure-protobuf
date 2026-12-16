"""Offline controls for the four-reply study. Run from the repository root."""
from collections import Counter
from copy import deepcopy
import gzip
import json
import unittest

import delivery as d


class Delivery(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.path = d.HERE / "delivery.json.gz"
        cls.data = json.loads(gzip.decompress(cls.path.read_bytes()))
        cls.rows = {tuple(r["job"]): r for r in cls.data["cells"]}

    def test_complete_balanced_schedule(self):
        self.assertEqual(len(d.read(self.path)), 64)
        for profile in d.PROFILES:
            blocks = [[(s, o) for b, p, s, o in d.schedule() if b == i and p == profile]
                      for i in range(4)]
            for order in blocks + list(zip(*blocks, strict=True)):
                self.assertCountEqual(order, d.ARMS)
            pairs = Counter(pair for block in blocks for pair in zip(block, block[1:]))
            self.assertEqual(len(pairs), 12)
            self.assertEqual(set(pairs.values()), {1})

    def test_reject_workload_drift(self):
        job = (0, "shared", "native", True)
        for path, value, reason in [
            (("server_ready", "transport"), "tonic", "server mismatch"),
            (("metrics", "first_response_samples"), 1, "observer state"),
            (("metrics", "warmup_successful_rpcs"), 32, "warmup"),
            (("metrics", "payload_validation"), "full-body", "client payload"),
            (("metrics", "successful_rpcs"), 1, "completed successfully"),
            (("metrics", "e2e_latency_nanos", "histogram", "total_count"), 1, "sample count"),
            (("commands", 1, 2), "0,1", "wrong schedule"),
        ]:
            row = deepcopy(self.rows[job])
            obj = row
            for key in path[:-1]:
                obj = obj[key]
            obj[path[-1]] = value
            with self.subTest(path=path), self.assertRaisesRegex(ValueError, reason):
                d.check(row, job)

    def test_published_table_and_paired_counts(self):
        rows = {job: row["metrics"] for job, row in self.rows.items()}
        self.assertIn("\n".join(d.table(rows)), (d.HERE / "README.md").read_text())
        for observe, metric, later in [(False, "e2e", 16), (True, "first_response", 15)]:
            pairs = [[rows[i, profile, peer, observe][metric + "_latency_nanos"]["p99_nanos"]
                      for peer in d.PEERS] for profile in d.PROFILES for i in range(4)]
            self.assertEqual(sum(native > tonic for native, tonic in pairs), later)

    def test_elapsed_after_first_uses_each_blocks_means(self):
        # Median of the per-block differences is 10, difference of medians is 55.
        rows = {job: deepcopy(row["metrics"]) for job, row in self.rows.items()}
        for i, (first, end) in enumerate(((1, 11), (2, 102), (90, 100), (100, 110))):
            m = rows[i, "shared", "native", True]
            m["first_response_latency_nanos"]["mean_nanos"] = 1000 * first
            m["e2e_latency_nanos"]["mean_nanos"] = 1000 * end
        result, = [v for p, observed, s, _, v in d.summaries(rows)
                   if p == "shared" and s == "native" and observed]
        self.assertEqual(result[-1], 10)


if __name__ == "__main__":
    unittest.main()
