"""Rejections and boundaries for the server-side deferred wake projection."""
from copy import deepcopy
import gzip
import json
import unittest

from deferred import HERE, STUDIES, anchors, check, extend, old, reader, replay


CALL = dict(sid=17, first=7, gate=9, poll_end=10, dispatch=50, resumed=56,
            submitted=60, decoded=83, exhausted=9)
TURNS = [[-3, 13, 82, 0], [13, 22, 80, 2], [22, 31, 82, 0], [33, 43, 82, 10]]
PEERS = [[19, 11, 46], [21, 43, 44], [23, 44, 48]]


class DeferredTests(unittest.TestCase):
    def test_thread_migration_and_spare_exit(self):
        self.assertEqual(check(CALL, [17, TURNS, PEERS], 32), dict(
            first=83, service=53, defer=40, ready=6, wall=19, turns=2,
            spare=1, siblings=3, delay=7, later=1))
        self.assertIsNone(check(CALL, [17, TURNS[:3], PEERS], 32)["delay"])

    def test_export_clips_partial_polls_and_admissions(self):
        raw = dict(polls=[[0, left] + [0]*12 + [100+a, 100+b, tid]
                          for a, b, tid, left in TURNS + [[44, 51, 82, 40]]],
                   clients=[[i*2+1, 100] for i in range(14)],
                   streams=[[100, 0, 0, 0, 0, 100]]*8)
        for _, a, b in [[17, 10, 60], *PEERS, [25, 45, 50], [27, 50, 65]]:
            raw["streams"].append([100+a, 0, 0, 0, 0, 100+b])
        record = dict(job=[2, 8, "native", "trace"],
                      tail=[[CALL.get(k) for k in old.COLUMNS]])
        self.assertEqual(extend(raw, record), [[2, 8, 17, TURNS, PEERS]])
        record["job"][1] = 1
        self.assertEqual(extend(raw, record), [])

    def test_clock_and_budget_rejections(self):
        for i, j, value in ((0, 0, 10), (0, 1, 9), (1, 0, 12), (1, 2, 0),
                            (2, 1, 21), (3, 1, 51), (3, 3, 129), (3, 3, True)):
            bad = deepcopy(TURNS)
            bad[i][j] = value
            with self.assertRaises(ValueError):
                check(CALL, [17, bad, PEERS], 32)
        with self.assertRaises(ValueError):
            check(dict(CALL, resumed=49), [17, TURNS, PEERS], 32)

    def test_sibling_rejections(self):
        for i, j, value in ((0, 0, 17), (0, 0, 18), (1, 0, 19), (2, 0, 65),
                            (0, 1, 10), (2, 1, 42), (1, 2, 42), (2, 2, 50)):
            bad = deepcopy(PEERS)
            bad[i][j] = value
            with self.assertRaises(ValueError):
                check(CALL, [17, TURNS, bad], 32)

    def test_wrong_capture_launch_or_stream(self):
        path = STUDIES["t"] / "results.gz"
        records = anchors(path, reader)
        with gzip.open(HERE / "t-results.gz", "rt") as f:
            data = json.load(f)
        self.assertEqual(len(replay(records, data, path)), 73)
        for i in range(3):
            bad = deepcopy(data)
            bad["events"][0][i] += 1
            with self.assertRaises(ValueError):
                replay(records, bad, path)
        with self.assertRaises(ValueError):
            replay(records, data, STUDIES["t"] / "repeat.gz")
        with self.assertRaises(ValueError):
            replay(records, dict(data, events=data["events"][:-1]), path)


if __name__ == "__main__":
    unittest.main()
