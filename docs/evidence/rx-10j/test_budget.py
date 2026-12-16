"""From the repo root run python3 -B docs/evidence/rx-10j/test_budget.py."""
from contextlib import redirect_stdout
from copy import deepcopy
import gzip
from io import StringIO
import json
from pathlib import Path
import unittest
from unittest.mock import Mock

import compare
import trace

PAIRED = Path(__file__).with_name("paired.json.gz")
CHARGE = Path(__file__).with_name("charge.json.gz")


def read(path):
    return json.loads(gzip.decompress(path.read_bytes()))


class ReplayTests(unittest.TestCase):
    def test_archives_and_order(self):
        self.assertEqual(read(PAIRED)["sha256"]["base"], read(CHARGE)["sha256"][0])
        for report, path in ((compare.report, PAIRED), (trace.report, CHARGE)):
            with self.subTest(path=path.name), redirect_stdout(StringIO()):
                report(path)
                data = read(path)
                rows = data["rows"]
                rows[0], rows[1] = rows[1], rows[0]
                archive = Mock()
                archive.read_bytes.return_value = gzip.compress(json.dumps(data).encode(), compresslevel=1)
                with self.assertRaises(ValueError):
                    report(archive)

    def test_client(self):
        row = read(PAIRED)["rows"][0]
        for key in ("first_response_samples", "successful_rpcs", "throughput_qps"):
            bad = deepcopy(row)
            bad["metrics"][key] -= 1
            with self.subTest(key=key), self.assertRaises(ValueError):
                compare.check(bad, row["job"])
        latency = row["metrics"][compare.TOTAL]
        latency["histogram"] = {"total_count": latency["samples"], "buckets": []}
        with self.assertRaisesRegex(ValueError, "histogram"):
            compare.compact({compare.TOTAL: latency, "service_latency_nanos": latency})

    def test_poll_counters(self):
        source = read(CHARGE)["rows"][0]["trace"]
        for field, delta in (("handlers", 1), ("fallback_messages", 1), ("entry", 129),
                             ("last", 6), ("last", 0), ("exit", 1)):
            bad = deepcopy(source)
            poll = next(p for p in bad["polls"] if p[-1] and sum(p[2:6]) == p[0])
            index = trace.NAMES.index(field)
            poll[index] = delta if field == "last" else poll[index] + delta
            with self.subTest(field=field, delta=delta), self.assertRaises(ValueError):
                trace.totals(bad)

    def test_small_calls_progress_during_bulk(self):
        archive = read(PAIRED.with_name("mixed.json.gz"))
        self.assertEqual(set(archive), {"base", "cand"})
        for run in archive.values():
            self.assertEqual(run["mode"], "diagnostic_smoke")
            self.assertFalse(run["qualification"]["qualified"])
            self.assertGreater(run["small_calls_while_bulk_in_flight"], 0)
            self.assertTrue(run["per_endpoint"]["post_drain_probe_success"])
            groups = run["per_workload_class"]
            self.assertEqual(set(groups), {"bulk_streams", "competing_small_rpcs"})
            for row in groups.values():
                self.assertGreater(row["offered_calls"], 0)
                self.assertEqual(row["offered_calls"], row["successful_calls"])
                self.assertFalse(row["status_errors"])
            bulk = groups["bulk_streams"]
            self.assertEqual(bulk["successful_stream_messages"], 64 * bulk["successful_calls"])


if __name__ == "__main__":
    unittest.main()
