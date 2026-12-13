"""Exercise the archived workload order, process accounting and validation."""
from contextlib import redirect_stdout
import copy
import csv
from collections import Counter, defaultdict
import gzip
from io import StringIO
from itertools import batched, permutations
import json
import unittest

import results
import windows


class Checks(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = json.loads(gzip.decompress((results.HERE / "cells.json.gz").read_bytes()))
        cls.rows = results.replay(cls.data)

    def test_design(self):
        self.assertEqual(len(self.rows), 96)
        positions = defaultdict(list)
        orders = Counter()
        for group in batched(self.rows[:90], 3):
            orders[tuple(r["arm"] for r in group)] += 1
            for i, r in enumerate(group):
                self.assertEqual(r["completed"] + r["rejected"], 4096)
                self.assertEqual(r["gap_ms"], 0)
                positions[r["rate"], r["pair"], r["arm"]].append(i)
        self.assertEqual(orders, Counter({p: 5 for p in permutations(results.ARMS)}))
        for rate in (2000, 8000):
            for pair in ("control", "native->native", "native->tonic", "tonic->native", "tonic->tonic"):
                for arm in results.ARMS:
                    self.assertCountEqual(positions[rate, pair, arm], range(3))
        for r in self.rows[90:]:
            self.assertEqual(r["completed"] + r["rejected"], 256)
            self.assertGreater(r["rejected"], 0)
            self.assertEqual(r["gap_ms"], 10)

    def test_reported_admission_and_lag(self):
        tests = {(2000, "base"): (566, 3, 0), (2000, "spin"): (518, 4, 0),
                 (2000, "sleep"): (370, 3, 0), (8000, "base"): (1050, 9, 0),
                 (8000, "spin"): (1458, 7, 1), (8000, "sleep"): (309, 11, 0)}
        for (rate, arm), expected in tests.items():
            rows = [r for r in self.rows[:90] if r["rate"] == rate and
                    r["arm"] == arm and r["pair"] != "control"]
            self.assertEqual(len(rows), 12)
            self.assertEqual(tuple(sum(r[k] for r in rows)
                                   for k in ("rejected", "workload_ok", "lag50_ok")), expected)
            self.assertFalse(any(r["lag50_ok"] and r["workload_ok"] for r in rows))
        matches = [g for g in batched(self.rows[:90], 3)
                   if g[0]["pair"] != "control" and len({r["completed"] for r in g}) == 1]
        self.assertEqual([(g[0]["block"], g[0]["rate"], g[0]["pair"]) for g in matches],
                         [(3, 8000, "tonic->native")])

    def test_matched_changes_and_empty_groups(self):
        output = StringIO()
        with redirect_stdout(output):
            results.summary(self.rows)
        summaries = {(r["rate"], r["kind"], r["from"], r["to"]): r
                     for r in csv.DictReader(output.getvalue().splitlines())}
        self.assertEqual(len(summaries), 12)
        for ref, expected in [("base", ("7", "68.97", "233.68", "7.32", "9.41")),
                              ("spin", ("4", "-0.81", "-0.87", "-0.77", "-3.76"))]:
            row = summaries["8000", "RPC", ref, "sleep"]
            self.assertEqual(tuple(row[k] for k in ("matched", "median_client_cpu_us_delta_pct",
                                                     "median_client_voluntary_delta_pct",
                                                     "median_client_involuntary_delta_pct",
                                                     "median_peer_cpu_us_delta_pct")), expected)
            empty = summaries["2000", "RPC", ref, "sleep"]
            self.assertEqual(empty["matched"], "0")
            self.assertEqual(empty["median_client_cpu_us_delta_pct"], "")

    def test_matched_duration_controls(self):
        data = json.loads(gzip.decompress((results.HERE / "windows.json.gz").read_bytes()))
        rows = windows.replay(data, results.BUILDS["base"])
        self.assertEqual(len(rows), 16)
        settings = {(2000, 1024), (2000, 4096), (8000, 4096), (8000, 16384)}
        adjacent = Counter()
        positions = defaultdict(list)
        for group in batched(rows, 4):
            keys = [(r["rate"], r["completed"] + r["rejected"]) for r in group]
            self.assertEqual(set(keys), settings)
            adjacent.update(zip(keys, keys[1:]))
            for i, key in enumerate(keys):
                positions[key].append(i)
        self.assertEqual(adjacent, Counter(permutations(settings, 2)))
        for order in positions.values():
            self.assertCountEqual(order, range(4))
        data["cells"][0]["job"]["count"] += 1
        with self.assertRaises(ValueError):
            windows.replay(data, results.BUILDS["base"])

    def test_process_totals_reconcile(self):
        first, last = self.data["cells"][0]["before"], self.data["cells"][-1]["peer_done"]
        for field in first:
            total = sum(r["client_" + field] + (r["peer_" + field] or 0) for r in self.rows)
            self.assertEqual(total, last[field] - first[field])
        for r in self.rows:
            for prefix in ("client_", "peer_"):
                if prefix == "peer_" and r["pair"] == "control":
                    self.assertIsNone(r["peer_cpu_us"])
                    continue
                self.assertEqual(r[prefix + "cpu_us"], r[prefix + "user_us"] + r[prefix + "system_us"])

    def test_compare_only_equal_admissions_within_one_triplet(self):
        group = copy.deepcopy(self.rows[3:6])
        for r, count in zip(group, (4096, 4050, 4050), strict=True):
            r["completed"], r["rejected"] = count, 4096 - count
        self.assertEqual(list(results.comparisons(group)), [(group[2], group[1])])
        group[1]["block"] += 1
        with self.assertRaises(ValueError):
            list(results.comparisons(group))
        self.assertFalse(list(results.comparisons(self.rows[90:])))

    def test_omissions_and_changed_settings(self):
        for fault in ("missing", "order", "binary", "patch", "workers", "placement"):
            data = copy.deepcopy(self.data)
            if fault == "missing":
                data["cells"].pop()
            elif fault == "order":
                data["cells"][:2] = data["cells"][1::-1]
            elif fault == "binary":
                data["binaries"]["sleep"] = data["binaries"]["base"]
            elif fault == "patch":
                data["sources"]["sleep.patch"] = ""
            elif fault == "workers":
                data["workers"] = 1
            else:
                data["cores"][1] = data["cores"][0]
            with self.subTest(fault=fault), self.assertRaises(ValueError):
                results.replay(data)

    def test_corrupt_rows(self):
        for index, path, value in [
            (0, "client_done.user_us", -1), (0, "peer_done", {}),
            (0, "client_done.involuntary", 0.5), (1, "before.voluntary", 0),
            (3, "peer_done", self.data["cells"][3]["client_done"]), (3, "peer_exit", 0),
            (0, "metrics.elapsed_nanos", 1), (1, "metrics.rate", 8000),
            (2, "metrics.throughput_qps", 0), (3, "metrics.payload_validation", "none"),
            (4, "metrics.offer_trace", {}), (5, "metrics.first_unoffered_ns", 0),
            (3, "metrics.e2e_latency_nanos.histogram.total_count", 0),
            (5, "metrics.throughput_qps", 0), (6, "metrics.scheduling_lag_nanos.p99", 10**12),
            (90, "ready.reply_gap_ms", "0"), (91, "metrics.queue_overflows", 0), (92, "exit", 0),
        ]:
            data = copy.deepcopy(self.data)
            target = data["cells"][index]
            *keys, name = path.split(".")
            for key in keys:
                target = target[key]
            target[name] = value
            with self.subTest(index=index, field=path), self.assertRaises(ValueError):
                results.replay(data)


if __name__ == "__main__":
    unittest.main()
