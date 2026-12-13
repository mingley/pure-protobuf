"""Reject partial or mismatched schedules even when the saved runs look fast."""

import copy
import gzip
import json
import unittest

import replay


class Checks(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = json.loads(gzip.decompress((replay.HERE / "cells.json.gz").read_bytes()))

    def test_both_orders_and_both_cpu_settings(self):
        rows = replay.replay(self.data)
        self.assertEqual(len(rows), 16)
        for mask in ("1", "1,2"):
            self.assertEqual(sum(r[1:3] == ("control", mask) for r in rows), 4)
        self.assertEqual(sum(row[3] + row[4] for row in rows if row[1] != "control"), 8 * 4096)

    def test_wrong_population_or_instrumentation(self):
        for index, key, value in [(0, "throughput_qps", 8000), (0, "rate", 500),
                                  (0, "unfinished_tasks", 1), (2, "first_unoffered_ns", 0),
                                  (2, "offer_trace", {}), (2, "offered_rpcs", 4095),
                                  (2, "duration_nanos", 511_874_999), (0, "elapsed_nanos", 0),
                                  (2, "payload_validation", "length-only")]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                data = copy.deepcopy(self.data)
                data["cells"][index]["metrics"][key] = value
                replay.replay(data)

    def test_missing_control(self):
        data = copy.deepcopy(self.data)
        data["cells"].pop()
        with self.assertRaises(ValueError):
            replay.replay(data)


if __name__ == "__main__":
    unittest.main()
