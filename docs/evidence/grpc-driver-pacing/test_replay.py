"""Reject unmatched runs and misleadingly fast partial results."""

import copy
import gzip
import json
import unittest

import replay


class Checks(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = json.loads(gzip.decompress((replay.HERE / "cells.json.gz").read_bytes()))

    def test_matched_and_reversed(self):
        lines = replay.replay(self.data)
        self.assertEqual(len(lines), 44)
        self.assertEqual([r[1:4] for r in lines[:20]], [r[1:4] for r in lines[39:19:-1]])
        for rate in (2000, 8000):
            for arm in ("base", "candidate"):
                rows = [r for r in lines[:40] if r[1] == rate and r[3] == arm]
                self.assertCountEqual([r[2] for r in rows], 2 * [
                    "control", "native->native", "native->tonic", "tonic->native", "tonic->tonic"])
                self.assertTrue(all(r[4] + r[5] == 4096 for r in rows))
        self.assertTrue(all(r[5] and r[4] + r[5] == 256 for r in lines[40:]))

    def test_saved_outcomes_include_every_miss(self):
        # Check the published screen directly from raw counts and unrounded times.
        groups = {}
        for row in self.data["cells"]:
            job = row["job"]
            if "control" in job or job["gap_ms"]:
                continue
            m = row["metrics"]
            lag = m["scheduling_lag_nanos"]["p50"]
            end = m["e2e_latency_nanos"]
            within_lag = 10 * lag <= end["p50_nanos"]
            within_budget = (100 * m["successful_rpcs"] >= 99 * m["offered_rpcs"]
                             and end["p99_nanos"] <= 5_000_000)
            self.assertFalse(within_lag and within_budget)
            key = (job["rate"], job["arm"])
            groups.setdefault(key, []).append((m["queue_overflows"], within_lag, within_budget))
        self.assertEqual({k: tuple(map(sum, zip(*v))) for k, v in groups.items()}, {
            (2000, "base"): (15, 0, 5), (2000, "candidate"): (106, 0, 4),
            (8000, "base"): (1057, 0, 5), (8000, "candidate"): (382, 1, 6),
        })

    def test_mixing_arms_or_missing_cells(self):
        for key in ("order", "missing", "binary", "patch"):
            data = copy.deepcopy(self.data)
            if key == "order":
                data["cells"][:2] = data["cells"][1::-1]
            elif key == "missing":
                data["cells"].pop()
            elif key == "binary":
                data["binaries"]["candidate"] = data["binaries"]["base"]
            else:
                data["sources"]["driver.patch"] = ""
            with self.subTest(key=key), self.assertRaises(ValueError):
                replay.replay(data)

    def test_incomplete_or_unfair_results(self):
        for index, field, value in [
            (0, "process_cpu_seconds", 0), (0, "metrics.rate", 8000),
            (1, "metrics.elapsed_nanos", 2_047_499_999), (1, "metrics.throughput_qps", 1),
            (2, "peer_cpu_seconds", 0), (2, "metrics.offer_trace", {}),
            (2, "metrics.first_unoffered_ns", 0), (2, "metrics.payload_validation", "none"),
            (2, "metrics.duration_nanos", 500_000_000), (2, "metrics.warmup_successful_rpcs", 31),
            (3, "metrics.e2e_latency_nanos.histogram.total_count", 0),
            (3, "metrics.scheduling_lag_nanos.p99", 10**12), (3, "metrics.throughput_qps", 0),
            (40, "ready.reply_gap_ms", "0"), (40, "metrics.queue_overflows", 0), (41, "exit", 0),
        ]:
            data = copy.deepcopy(self.data)
            target = data["cells"][index]
            *parts, leaf = field.split(".")
            for part in parts:
                target = target[part]
            target[leaf] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                replay.replay(data)


if __name__ == "__main__":
    unittest.main()
