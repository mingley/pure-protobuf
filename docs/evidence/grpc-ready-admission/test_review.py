"""Regression checks for admission attribution and the archived comparisons."""
from collections import Counter
from copy import deepcopy
import gzip
import json
import unittest

import review


class Checks(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = json.loads(gzip.decompress((review.HERE / "cells.json.gz").read_bytes()))
        cls.cells = cls.data["cells"]
        cls.rows, cls.misses = review.replay(cls.data)

    def test_design_and_coverage(self):
        self.assertEqual(len(self.rows), 32)
        first = Counter((r["rate"], r["count"], r["arm"]) for r in self.rows[::2])
        self.assertEqual((len(first), set(first.values())), (8, {2}))
        for arm, rejected in (("trace", 869), ("plain", 531)):
            runs = [r for r in self.rows if r["arm"] == arm]
            self.assertEqual(sum(r["count"] for r in runs), 102400)
            self.assertEqual(sum(r["rejected"] for r in runs), rejected)
        traced = [r for r in self.rows if r["arm"] == "trace"]
        self.assertEqual([sum(r[k] for r in traced) for k in (
            "observed_ok", "observed_rejected", "unseen_ok", "unseen_rejected", "pre_late", "post_only_late"
        )], [52813, 435, 48718, 434, 42099, 269])
        self.assertEqual(Counter(r["pending"] for r in self.misses), {31: 50, 32: 385})
        self.assertEqual(sum(r["next_due"] for r in self.misses), 431)

    def test_paired_comparisons(self):
        pairs = list(review.paired(self.rows))
        self.assertEqual(Counter(r["first"] for r in pairs), {"trace": 3, "plain": 6})
        self.assertTrue(all(r["completed"] == r["count"] for r in pairs))
        self.assertEqual(sum(r["client_cpu_us_pct"] > 0 for r in pairs), 7)
        self.assertAlmostEqual(pairs[0]["client_cpu_us_pct"], -37.37, places=2)

    def test_mode_order_and_outcomes(self):
        plain, traced = self.cells[:2]
        for bad in (dict(plain, exit=1), traced, dict(plain, client_done=plain["before"]),
                    dict(plain, metrics=traced["metrics"]),
                    dict(plain, metrics=dict(plain["metrics"], unfinished_tasks=1))):
            with self.assertRaises(ValueError):
                review.replay(dict(self.data, cells=[bad, *self.cells[1:]]))

    def test_admission_can_follow_a_zero_snapshot(self):
        m = deepcopy(self.cells[1]["metrics"])
        expected = review.analyze(m)
        m["offer_trace"]["offers"][50]["permits_before"] = 0
        self.assertEqual(review.analyze(m), expected)

    def test_observation_and_lag_bounds(self):
        for key, value in (("scheduled_ns", 1), ("offered_ns", 0), ("task_start_ns", None),
                           ("task_finish_ns", 0), ("admitted", False), ("outcome", "unfinished")):
            m = deepcopy(self.cells[1]["metrics"])
            m["offer_trace"]["offers"][2][key] = value
            with self.assertRaises(ValueError):
                review.analyze(m)
        for key in ("p50", "p99", "max"):
            m = deepcopy(self.cells[1]["metrics"])
            m["scheduling_lag_nanos"][key] += 1
            with self.assertRaisesRegex(ValueError, "lag"):
                review.analyze(m)

    def test_no_poll_or_free_permit_on_rejection(self):
        for key, value in (("task_start_ns", 0), ("permits_before", 1), ("outcome", "success")):
            m = deepcopy(self.cells[2]["metrics"])
            next(o for o in m["offer_trace"]["offers"] if not o["admitted"])[key] = value
            with self.assertRaisesRegex(ValueError, "permit rejection"):
                review.analyze(m)

    def test_omission_is_distinct_from_rejection(self):
        m = deepcopy(self.cells[5]["metrics"])
        m["offer_trace"]["omitted"] -= 1
        with self.assertRaisesRegex(ValueError, "coverage"):
            review.analyze(m)
        m = deepcopy(self.cells[2]["metrics"])
        m["rejected_tasks"] -= 1
        m["completed_tasks"] += 1
        with self.assertRaisesRegex(ValueError, "unobserved"):
            review.analyze(m)


if __name__ == "__main__":
    unittest.main()
