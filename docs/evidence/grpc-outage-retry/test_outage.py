"""Offline regression checks for the archived outage report."""
import copy
import gzip
import json
import unittest

import outage


class ReplayTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rows = json.loads(gzip.decompress(outage.READBACK.read_bytes()))

    def setUp(self):
        self.row = copy.deepcopy(self.rows[0])

    def test_all_cases(self):
        for key, row in zip(outage.cases(), self.rows, strict=True):
            self.assertEqual(key, (row["client"], row["limited"], row["pushback"]))
            outage.check(row)

    def test_missing_call(self):
        self.row["calls"][0].clear()
        with self.assertRaisesRegex(AssertionError, "never reached"):
            outage.check(self.row)

    def test_duplicate_attempt(self):
        self.row["calls"][0][2][0] = "1"
        with self.assertRaises(AssertionError):
            outage.check(self.row)

    def test_next_wave_starts_early(self):
        # The first ID in the wave is not necessarily the first to arrive.
        first = self.row["calls"][:outage.WIDTH]
        self.row["calls"][outage.WIDTH + 1][0][1] = max(c[-1][2] for c in first) - 1
        with self.assertRaises(AssertionError):
            outage.check(self.row)

    def test_failed_attempts_counted_in_body(self):
        self.row["wire"]["request_data"] -= 9
        with self.assertRaises(AssertionError):
            outage.check(self.row)

    def test_missing_end_stream(self):
        headers = bytes.fromhex("000001 01 04 00000001 82")
        data = bytes.fromhex("000001 00 01 00000001 41")
        self.assertEqual(outage.frames(headers + data), ({1}, 1))
        with self.assertRaises(AssertionError):
            outage.frames(headers + data[:-1])


if __name__ == "__main__":
    unittest.main()
