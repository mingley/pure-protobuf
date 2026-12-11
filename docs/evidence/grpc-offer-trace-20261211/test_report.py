"""Small controls for interpreting the trace, plus checks on every archived cell."""

import gzip
import json
import unittest

import report


class OfferReport(unittest.TestCase):
    def test_classification(self):
        # Two admissions. The three rejections precede both starts, then one
        # start, then neither start. No completion timestamp is assumed.
        seq = [(True, 2, 25), (True, 1, 35), (False, 0, None),
               (False, 0, None), (False, 0, None)]
        rows = [dict(scheduled_ns=i * 10, offered_ns=i * 10, permits_before=free,
                     admitted=ok, task_start_ns=start)
                for i, (ok, free, start) in enumerate(seq)]
        self.assertEqual(report.analyze(rows, 2, 10, 100), (1, 1, 1, 10, 10, 0, 20, 20))
        rows[1]["permits_before"] = 0  # A permit may be returned before the try.
        self.assertEqual(report.analyze(rows, 2, 10, 100)[:3], (1, 1, 1))
        rows[2]["task_start_ns"] = 42
        with self.assertRaisesRegex(ValueError, "invalid rejection"):
            report.analyze(rows, 2, 10, 100)

    def test_out_of_order_starts_and_equal_timestamps(self):
        rows = [
            dict(scheduled_ns=0, offered_ns=1, permits_before=2, admitted=True, task_start_ns=80),
            dict(scheduled_ns=10, offered_ns=13, permits_before=1, admitted=True, task_start_ns=20),
            dict(scheduled_ns=20, offered_ns=20, permits_before=0, admitted=False, task_start_ns=None),
        ]
        self.assertEqual(report.analyze(rows, 2, 10, 100)[:3], (0, 1, 0))

    def test_complete_capture(self):
        data = json.loads(gzip.decompress((report.HERE / "offers.json.gz").read_bytes()))
        rows = report.replay(data)
        self.assertEqual(len(rows), 12)
        self.assertEqual(sum(row[4] + row[5] for row in rows), 36864)
        data["cells"][0]["metrics"]["offer_trace"]["omitted"] = 1
        with self.assertRaisesRegex(ValueError, "incomplete trace"):
            report.replay(data)
        data["cells"].pop(0)
        with self.assertRaisesRegex(ValueError, "incomplete run"):
            report.replay(data)


if __name__ == "__main__":
    unittest.main()
