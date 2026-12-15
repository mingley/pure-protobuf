"""Offline checks for the scheduled retry ledger and HTTP/2 control."""
import copy
import unittest

import load
import report


class Scheduled(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rows = report.replay()

    def test_matrix(self):
        for key, row in zip(report.cases(), self.rows, strict=True):
            self.assertEqual(key, tuple(row[k] for k in ("client", "channels", "pushback", "control")))
            result = report.check(row)
            if row["control"]:
                self.assertEqual(result["dropped"], [12])
                self.assertEqual(result["rejected"], [20])
                self.assertIn(16, result["late"])
                self.assertFalse(result["eligible"])
            else:
                self.assertEqual(result["outage"], 39 if row["channels"] == 1 else 46)

    def test_same_address_requires_independent_connections(self):
        row = copy.deepcopy(next(r for r in self.rows if r["channels"] == 2))
        row["wire"].popitem()
        with self.assertRaises(AssertionError):
            report.check(row)

    def test_out_of_order_recovery_is_recorded(self):
        rows = report.replay(report.ARCHIVE.with_name("repeat.json.gz"))
        results = [report.check(r) for r in rows]
        overlaps = [r for r in results if r["overlap"]]
        self.assertEqual(len(overlaps), 1)
        self.assertEqual(overlaps[0]["handler_gap"], -170)
        self.assertEqual(overlaps[0]["client_gap"], -603)
        self.assertFalse(overlaps[0]["eligible"])

    def test_wrong_attempt_header(self):
        row = copy.deepcopy(self.rows[0])
        next(e for e in row["handlers"] if e[2] == "1")[2] = "2"
        with self.assertRaises(AssertionError):
            report.check(row)

    def test_extra_stream(self):
        row = copy.deepcopy(self.rows[0])
        next(iter(row["wire"].values()))["messages"].append([501, 0, False])
        with self.assertRaises(AssertionError):
            report.check(row)

    def test_wrong_wire_id(self):
        row = copy.deepcopy(self.rows[0])
        next(iter(row["wire"].values()))["messages"][0][1] = 42
        with self.assertRaises(AssertionError):
            report.check(row)

    def test_late_dispatch_rejects_comparison(self):
        row = copy.deepcopy(self.rows[0])
        for i, call in enumerate(row["calls"]):
            t = i * load.INTERVAL
            call[:3] = [t, t, t + 20000]
        self.assertTrue(report.check(row)["eligible"])
        row["calls"][0][1] = 2001
        result = report.check(row)
        self.assertFalse(result["eligible"])
        self.assertEqual(result["late"], [])
        row["calls"][0][1] = load.INTERVAL
        self.assertEqual(report.check(row)["late"], [0])

    def test_expiry_distinct_from_local_rejection(self):
        row = copy.deepcopy(self.rows[-1])
        row["calls"][12][3] = load.REJECTED
        with self.assertRaises(AssertionError):
            report.check(row)

    def test_expiry_during_pushback(self):
        row = copy.deepcopy(self.rows[-1])
        row["calls"][0][3] = load.UNAVAILABLE
        with self.assertRaises(AssertionError):
            report.check(row)


class Transport(unittest.TestCase):
    headers = bytes.fromhex("000001 01 04 00000001 82")
    reset = bytes.fromhex("000004 03 00 00000001 00000008")
    data = bytes.fromhex("000009 00 00 00000001 0000000004 0a023030")

    def test_empty_cancel_has_no_message(self):
        result = load.connection(load.outage.PREFACE + self.headers + self.reset, b"")
        self.assertEqual(result["resets"], [1])
        self.assertEqual(result["messages"], [])

    def test_reject_incomplete_or_payload_reset(self):
        for frames in (self.headers, self.headers + self.reset[:-1],
                       self.headers + self.data + self.reset):
            with self.assertRaises(AssertionError):
                load.streams(frames)


if __name__ == "__main__":
    unittest.main()
