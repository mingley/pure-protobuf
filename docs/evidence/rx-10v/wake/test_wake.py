"""Reject misjoined clocks, missing workers and contamination across arms."""
from collections import Counter
from pathlib import Path
import unittest

import wake

# sid, start, poll CPU bracket, CPU/TID, dispatch CPU bracket, CPU/TID, resumed, TID
ROW = [17, 10, 28, 30, 100, 8, 48, 50, 115, 8, 55, 9]


def example(row):
    call = dict(sid=17, exhausted=15, poll_end=20, dispatch=40, resumed=45)
    return dict(clocks=[row], tail=[[call.get(k) for k in wake.old.COLUMNS]], deferred=1)


class Check(unittest.TestCase):
    def test_interval(self):
        self.assertEqual(wake.check(example(ROW), 32), [ROW])
        v = wake.interval(ROW)
        self.assertEqual(v, dict(cpu=15, wall=20, lower=15/22, upper=15/18, share=.75, width=4))
        # Clock rates differ and noise at short durations must remain visible.
        over = ROW.copy()
        over[8] = 124
        self.assertGreater(wake.interval(over)["lower"], 1)

    def test_migration(self):
        moved = ROW.copy()
        moved[8:10] = [9, 9]  # Absolute CPU may fall on a different OS thread.
        wake.check(example(moved), 32)
        self.assertIsNone(wake.interval(moved))
        moved[6] = 30
        moved[8:10] = [105, 8]
        wake.check(example(moved), 32)
        self.assertIsNone(wake.interval(moved))

    def test_reject(self):
        for key, value in [(0, 19), (1, 11), (2, 31), (3, 29), (4, -1), (5, 0),
                           (6, 52), (7, 49), (8, 99), (9, False), (10, 65), (11, 0)]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                row = ROW.copy()
                row[key] = value
                wake.check(example(row), 32)
        with self.assertRaises(ValueError):
            wake.check(dict(example(ROW), clocks=[]), 32)

    def test_owner(self):
        data = [0]*35
        data[15], data[24], data[32], data[22], data[33] = 25, 27, 30, 50, 55
        raw = dict(clients=[[17, 10, 70, 80]], streams=[data], cpu=[[28, 100, 8, 48, 115, 8]],
                   polls=[[0]*14+[20, 33, 8], [0]*14+[54, 64, 9]])
        self.assertEqual(wake.clocks(raw), [ROW])
        raw["cpu"][0][2] = 9
        with self.assertRaises(ValueError):
            wake.clocks(raw)
        data[15] = 0
        with self.assertRaises(ValueError):
            wake.clocks(raw)

    def test_union_uses_each_thread_once(self):
        overlap = [19, 10, 38, 40, 108, 8, 58, 60, 123, 8, 62, 8]
        nested = [21, 10, 41, 42, 110, 8, 46, 47, 113, 8, 48, 8]
        other = [23, 10, 38, 40, 22, 7, 53, 55, 29, 7, 56, 7]
        later = [25, 10, 88, 90, 150, 8, 98, 100, 156, 8, 101, 8]
        moved = [27, 10, 35, 36, 8, 4, 45, 46, 110, 8, 55, 8]
        rows = [nested, overlap, other, later, ROW, moved]
        self.assertEqual(sorted(wake.merge(rows)), [(10, 6), (15, 7), (30, 23)])
        self.assertEqual(list(wake.merge([moved])), [])

    def test_saved_arms(self):
        trace = wake.channel.load(Path("docs/evidence/rx-10t/reader/results.gz"))[0]
        headers = []
        for name in ("results", "repeat"):
            data = wake.channel.load(Path(__file__).with_name(name+".gz"))
            wake.validate(data)
            self.assertEqual(data[-1]["throttles"], 0)
            self.assertEqual((data[0]["count"], data[0]["blocks"]), (2048, 4))
            for k in ("pin", "hashes", "cpus", "workers", "client_probe"):
                self.assertEqual(data[0][k], trace[k])
            headers.append(data[0])
            data[1]["arm"] = "repeat"
            with self.assertRaises(ValueError):
                wake.validate(data)
        self.assertEqual(*headers)

    def test_rotation(self):
        jobs = list(wake.jobs(4))
        self.assertEqual(len(jobs), 32)
        first = jobs[::2]
        self.assertEqual(Counter((a, j[2]) for a, j in first),
                         {(a, p): 2 for a in wake.ARMS for p in ("native", "tonic")})
        for k in range(4):
            self.assertEqual(sorted(a for a, _ in first[k::4]), sorted(wake.ARMS))
        for arm, job in jobs:
            s, c = wake.run.commands(job, 2048)
            self.assertIn("--response-channel-depth=8", s)
            self.assertIn("--transport=native", c)
            self.assertEqual(job[3] == "trace", arm in ("trace", "wake"))


if __name__ == "__main__":
    unittest.main()
