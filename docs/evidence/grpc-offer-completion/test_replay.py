"""Negative controls for per-call attribution and archive consistency."""

import gzip
import json
import unittest

import replay


class TraceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = json.loads(gzip.decompress((replay.HERE / "cells.json.gz").read_bytes()))

    def test_replay_all_cells(self):
        results = replay.replay(self.data)
        self.assertEqual(len(results), 10)
        self.assertEqual(sum(row[3] + row[4] for row in results), 8 * 4096 + 2 * 256)

    def test_wrong_timestamp_or_population_is_rejected(self):
        base = self.data["cells"][0]["metrics"]
        for name in ("incomplete", "partial", "early", "error", "dropped", "histogram"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                m = json.loads(json.dumps(base))
                trace = m["offer_trace"]
                call = next(x for x in trace["offers"] if x["admitted"])
                if name == "incomplete":
                    trace["omitted"] = 1
                elif name == "partial":
                    m["first_unoffered_ns"] = m["duration_nanos"]
                elif name == "early":
                    call["task_finish_ns"] = call["task_start_ns"] - 1
                elif name == "error":
                    call["outcome"] = "error"
                elif name == "dropped":
                    m["failed_rpcs"] = 1
                else:
                    m["service_latency_nanos"]["p99_nanos"] += 1
                replay.split(m)

    def test_crossings_belong_to_each_call(self):
        # First three calls miss in different phases. The fourth ends on the limit.
        offers = [dict(scheduled_ns=i * 10**6, admitted=True, outcome="success",
                       offered_ns=(i + a) * 10**6, task_start_ns=(i + b) * 10**6,
                       task_finish_ns=(i + c) * 10**6)
                  for i, (a, b, c) in enumerate([(6, 7, 8), (5, 7, 9), (1, 5, 10), (1, 4, 5)])]

        def summary(lo, mid, hi, mean):
            return dict(histogram=dict(total_count=4), min_nanos=lo * 10**6, p50_nanos=mid * 10**6,
                        p99_nanos=hi * 10**6, max_nanos=hi * 10**6, mean_nanos=mean * 10**6)

        m = dict(offer_trace=dict(offers=offers, limit=4, omitted=0), offered_rpcs=4,
                 successful_rpcs=4, completed_rpcs=4, dispatched_rpcs=4, duration_nanos=12_000_000,
                 status_errors={}, attempted_rpcs=4, queue_overflows=0, unstarted_rpcs=0, unfinished_rpcs=0, failed_rpcs=0, timeouts=0,
                 e2e_latency_nanos=summary(5, 9, 10, 8), service_latency_nanos=summary(1, 2, 5, 2.25),
                 scheduling_lag_nanos=dict(p50=7_000_000, p99=7_000_000, max=7_000_000))
        result = replay.split(m)
        self.assertEqual(result[2:6], (1, 1, 0, 1))
        self.assertEqual(result[-4:], (10_000_000, 1_000_000, 4_000_000, 5_000_000))


if __name__ == "__main__":
    unittest.main()
