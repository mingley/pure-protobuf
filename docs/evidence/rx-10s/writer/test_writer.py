"""Verify socket boundaries, stream joins and retained RX-10s counts offline."""
from copy import deepcopy
from pathlib import Path
from statistics import median
import unittest

from writer import PRIOR, channel, extract, groups, measure, payloads
from test_pair import trace

HERE = Path(__file__).resolve().parent


class WriterTests(unittest.TestCase):
    def test_split_header(self):
        raw = trace(True)
        # The first write includes the DATA header but no payload byte.
        raw["channel"] = [[1, 41, 73, 71, 72]]
        data, first = payloads(raw)
        self.assertEqual(first, {1: 1})
        self.assertEqual(data[:2], [[], [[1, 900], [1, 91]]])
        one, = extract(raw, [1], True)
        self.assertEqual(one[1], [])
        self.assertEqual(one[2], data[1])

    def test_distinct_events(self):
        c = dict(sid=1, data_start=30, data_submit=10, decoded=72,
                 frame_end=42, submitted=11, first=5)
        event = [1, [[-1, 3, 10, [[3, 10]]], [5, 9, 20, [[5, 10]]]],
                 [[7, 1], [1, 3]], [[5, 4, -1]], [[11, 13]]]
        item = measure(c, event, 4, True)
        self.assertTrue(all(item[k] for k in ("preceding", "overlap", "shared", "crossed", "passed")))
        for i, bad in [(0, 3), (1, [[2, 21, 8, []]]), (1, [[3, 4, 7, [[1, 2]]]]),
                       (2, [[1, 2], [4, 1]]), (2, []), (3, [[5, 8, -1]]), (4, [[10, 30]])]:
            row = deepcopy(event)
            row[i] = bad
            with self.assertRaises(ValueError):
                measure(c, row, 4, True)

    def test_retained_results(self):
        observed = []
        for name in ("results.gz", "repeat.gz"):
            prev, rows = channel.load(PRIOR/name), channel.load(HERE/name)
            data = groups(prev, rows)
            for peer, deferred in (("native", False), ("native", True), ("tonic", False)):
                cases = data[8, peer, deferred, False]
                fields = ("preceding", "shared", "crossed", "majority", "post", "service")
                observed.append([len(cases), median(c["wait"] for c in cases),
                                 *(sum(c[k] for c in cases) for k in fields),
                                 *(median(c["wait"] for c in cases if c["preceding"] == flag)
                                   for flag in (True, False))])
            with self.assertRaises(ValueError):
                groups(prev, rows[::-1])
        self.assertEqual(observed, [
            [65, 12308, 23, 0, 2, 0, 26, 3, 21432, 10685.5],
            [43, 13360, 22, 0, 0, 0, 4, 38, 29659, 8873],
            [99, 30440, 73, 0, 0, 5, 35, 1, 37215, 19804.5],
            [35, 10666, 12, 0, 0, 0, 15, 3, 22062.5, 5317],
            [81, 13080, 42, 2, 0, 0, 1, 78, 21727, 8813],
            [83, 20510, 49, 0, 0, 1, 22, 11, 31576, 2048.5],
        ])


if __name__ == "__main__":
    unittest.main()
