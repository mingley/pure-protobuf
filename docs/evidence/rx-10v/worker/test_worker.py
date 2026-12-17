"""Check the CPU bounds and retain the original worker identity."""
from copy import deepcopy
import gzip
import json
import unittest

import worker

# Two brackets with 120 ns of outer wall, 80 ns of thread CPU.
CLOCK = [17, 10, 20, 30, 100, 7, 130, 140, 180, 7, 145, 8]
WRITES = [[40, 60, 7, False, [[19, "T"]], [[19, 31, 35]]],
          [60, 115, 7, False, [[19, "D"], [21, "D"]], [[19, 31, 35], [21, 20, 40]]]]
POLL = [35, 120, 7, 2, WRITES]


def sample(poll):
    return worker.measure(CLOCK, CLOCK, [poll], 32, {})


class Worker(unittest.TestCase):
    def test_clock_margin_and_shared_write(self):
        row = sample(POLL)
        self.assertEqual(row["connection_min"], 45)
        self.assertEqual(row["socket_min"], 35)
        self.assertEqual(row["socket_sensitive"], 34)
        self.assertEqual(row["queued_time"], 75)
        self.assertEqual(row["fresh_time"], 20)
        self.assertEqual(row["fresh_time_min"], 0)
        self.assertEqual(row["trailers"], 1)

    def test_trailer_after_matching_data_only(self):
        p = deepcopy(POLL)
        p[4][0][4] = [[19, "D"]]
        p[4][1][4] = [[19, "T"], [21, "T"]]
        self.assertEqual(sample(p)["adjacent"], 0)
        p[4][1][4].pop()
        p[4][1][5].pop()
        self.assertEqual(sample(p)["trailer_time"], 55)

    def test_preexisting_stream_excludes_whole_write(self):
        p = deepcopy(POLL)
        p[4][1][5][1][2] = CLOCK[3]
        self.assertEqual(sample(p)["queued_time"], 20)

    def test_wrong_thread_or_interval(self):
        for pos, value in ((0, 29), (1, 131), (2, 8), (3, 1)):
            p = deepcopy(POLL)
            p[pos] = value
            with self.assertRaises(ValueError):
                sample(p)

    def test_overlapping_or_misjoined_writes(self):
        for pos, value in ((0, 59), (1, 121), (2, 8), (5, []),
                           (5, [[19, 31, 36]]), (5, [[22, 31, 35]])):
            p = deepcopy(POLL)
            p[4][1][pos] = value
            with self.assertRaises(ValueError):
                sample(p)

    def test_capture_totals(self):
        for name, windows, cpu, writes, fresh, adjacent in (
            ("results", 11, 10261149, 767, 725, 194), ("repeat", 28, 34402738, 2107, 1879, 210)
        ):
            with gzip.open(worker.HERE/(name+".gz"), "rt") as f:
                packet = json.load(f)
            records, digest = worker.anchors(name)
            totals = worker.replay(packet, records, digest)
            self.assertEqual([totals[k] for k in ("windows", "cpu", "writes", "fresh")],
                             [windows, cpu, writes, fresh])
            self.assertEqual(totals["adjacent"], adjacent)
            with self.assertRaises(ValueError):
                worker.replay(packet, records, "different")
            packet["blocks"][0][1][0][2] = 0
            with self.assertRaises(ValueError):
                worker.replay(packet, records, digest)


if __name__ == "__main__":
    unittest.main()
