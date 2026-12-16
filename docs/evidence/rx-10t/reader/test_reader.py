"""RX-10t offline synthetic tests for short reads, frame splits and overlap."""
from copy import deepcopy
import gzip
import json
from pathlib import Path
import tempfile
import unittest

from reader import channel, check_peers, compact, progress, export, intervals, run, schedule, validate
from test_channel import sample


def fixture(job):
    row = sample(job)
    if job[-1] == "trace":
        # First DATA header stops at byte 25. The first reply spans two
        # frames. Its last frame is read before the writer timestamps return.
        calls = []
        for a,b,n,k in [(69, 76, 25, 1), (77, 78, 1000, 1), (79, 81, 1919, 1), (91, 95, 1254, 2)]:
            calls.append([a,b,sum(c[4] for c in calls),2048,n,1,0,2,k])
        row["reads"] = dict(connects=1, frames=list(row["raw"]["frames"]), calls=calls, bytes=4198)
    return row


class ReaderTests(unittest.TestCase):
    def test_read_split_and_rejections(self):
        job = [0, 8, "native", "trace"]
        row = fixture(job)
        self.assertEqual(compact(row, job, 1)["reads"], [[1, 67, 68, 69, 71, 85]])
        for name in ("calls", "frames", "bytes", "connects", "early", "late"):
            bad = deepcopy(row)
            obj = bad["reads"]
            if name == "early":
                obj["calls"][2][:2] = [78, 79]  # Before the final bytes were written.
            elif name == "late":
                obj["calls"][2][1] = 83  # After the client recorded decode.
            elif name == "frames":
                obj["frames"][0] = (3, 7, 1, 4)
            else:
                obj[name] = [] if name == "calls" else 2
            with self.subTest(name=name), self.assertRaises(ValueError):
                compact(bad, job, 1)

    def test_read_coalescing(self):
        job = [0, 8, "tonic", "trace"]
        row = fixture(job)
        row["reads"]["calls"][:3] = [[69, 81, 0, 4096, 2944, 1, 0, 1, 3]]
        self.assertEqual(compact(row, job, 1)["reads"], [[1, 59, 71, 59, 71, 85]])
        for end in (65, 70, 80, 81, 83):
            i = intervals(dict(frame_end=end, frame_begin=69, frame_read=80, decoded=82, payload_end=80))
            self.assertEqual(i["until_read"]+i["in_read"]+i["after_read"], max(0, 82-end))
            self.assertEqual(i["read_to_decode"], 2)

    def test_overlapping_calls(self):
        raw = dict(clients=[[1, 100, 200, 205], [3, 99, 125, 140], [5, 124, 128, 130],
                            [7, 131, 180, 220], [9, 170, 200, 210]])
        # Read ended at 125. Exclude ties at either boundary and retain
        # both a call already in progress and one that started after 125.
        c = dict(sid=1, frame_read=25, decoded=100)
        row, = progress(raw, [[1]], [[1, 5, 10, 21, 25, 103]])
        self.assertEqual(check_peers(c, row, 5), [[5, 24, 28], [7, 31, 80]])
        for bad in ([1, 0, 70], [8, 2, 60], [5, 25, 25], [7, 30, 100], [5, 50, 45]):
            with self.assertRaises(ValueError):
                check_peers(c, [1, [bad]], 5)

    def test_controls_and_export(self):
        raw = [dict(pin=run.PIN, workers=2, count=1, blocks=1, trace_only=False,
                    hashes={k: str(i)*64 for i,k in enumerate(("stock", "obs", "socket.so"))},
                    client_probe="a"*64, cpus=[0], begin=dict(nr_throttled=0))]
        raw.extend(fixture(j) for j in schedule(1, False))
        raw.append(dict(end=dict(nr_throttled=1)))
        with tempfile.TemporaryDirectory() as tmp:
            src, dst = (Path(tmp)/s for s in ("raw.gz", "small.gz"))
            src.write_bytes(gzip.compress("".join(json.dumps(r)+"\n" for r in raw).encode()))
            export(src, dst)
            rows = channel.load(dst)
        self.assertEqual(len(rows), 8)
        self.assertEqual(len(validate(rows)), 2)
        with self.assertRaises(ValueError):
            validate(rows[:1]+rows[2:])
        for values in ([], [[3,67,68,69,71,85]], [[1,67,68,69,73,85]], [[1,67,68,67,71,85]]):
            bad = deepcopy(rows)
            bad[-2]["reads"] = values
            with self.assertRaises(ValueError):
                validate(bad)


if __name__ == "__main__":
    unittest.main()
