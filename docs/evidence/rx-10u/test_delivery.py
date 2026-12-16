"""Offline RX-10u checks, including split DATA, truncation and clock controls."""
from copy import deepcopy
import gzip
import json
from pathlib import Path
import tempfile
import unittest

from delivery import HERE, PREVIOUS, bounds, project, reader, summarize, validate
from test_reader import fixture


def call(**updates):
    c = dict(sid=3, frame_begin=100, frame_read=125, trailers_read=200, decoded=400,
             peers=[[1, 124, 140], [5, 125, 144], [7, 130, 151]])
    return dict(c, **updates)


PAIR = [3, [100, 125, 700, 300], [145, 177, 1000, 200]]


class TestDelivery(unittest.TestCase):
    def test_later_call_must_start_after_read(self):
        self.assertEqual(bounds(call(), PAIR), (400, 275, 255, 249))
        self.assertEqual(bounds(call(peers=[]), PAIR)[-1], 0)
        with self.assertRaises(ValueError):
            bounds(call(peers=[[7, 130, 143]]), PAIR)

    def test_no_later_read_or_decode_already_recorded(self):
        ended = call(trailers_read=125, peers=[])
        self.assertEqual(bounds(ended, [*PAIR[:2], None]), (400, 275, 0, 0))
        self.assertEqual(bounds(call(decoded=140, peers=[]), PAIR), (140, 15, 0, 0))
        self.assertEqual(summarize([(200, 100, 100, 60)]), [1, 0, 0, 0])

    def test_bad_successors_and_wrong_stream(self):
        for successor in (None, [124, 177, 1000, 200], [145, 201, 1000, 1],
                          [145, 177, 1001, 200], [145, 177, 1000, True], [145, 177, 1000, 0]):
            with self.subTest(successor=successor), self.assertRaises(ValueError):
                bounds(call(), [*PAIR[:2], successor])
        for update in (dict(sid=5), dict(frame_read=126)):
            with self.subTest(update=update), self.assertRaises(ValueError):
                bounds(call(**update), PAIR)

    def test_raw_projection_split_frame_and_failed_read(self):
        cfg = dict(pin=reader.run.PIN, workers=2, count=1, blocks=1, trace_only=False,
                   hashes={k: str(i)*64 for i,k in enumerate(("stock", "obs", "socket.so"))},
                   client_probe="a"*64, cpus=[0], begin=dict(nr_throttled=0))
        raw = [cfg, *(fixture(j) for j in reader.schedule(1, False)), dict(end=dict(nr_throttled=1))]
        for row in raw[1:-1]:
            if "reads" in row:
                row["reads"]["calls"].insert(3, [84, 85, 2944, 2048, -1, 1, 11, 2, 0])
        with tempfile.TemporaryDirectory() as td:
            src, dst = (Path(td)/s for s in ("raw.gz", "previous.gz"))
            src.write_bytes(gzip.compress("".join(json.dumps(r)+"\n" for r in raw).encode()))
            reader.export(src, dst)
            data = project(src, dst)
            self.assertEqual(len(validate(dst, data)), 2)
            self.assertEqual(data["traces"][0][1], [[1, [69, 71, 1025, 1919], [81, 85, 2944, 1254]]])
            for bad in (dict(data, source="0"*64), dict(data, traces=data["traces"][:-1])):
                with self.assertRaises(ValueError):
                    validate(dst, bad)
            bad = deepcopy(data)
            bad["traces"][0][1].clear()
            with self.assertRaises(ValueError):
                validate(dst, bad)

    def test_retained_tail_bounds(self):
        for name, totals, control in (("results", [34, 9, 9, 9], [88, 6, 5, 2]),
                                      ("repeat", [62, 9, 9, 7], [79, 7, 3, 1])):
            data = json.loads((HERE / (name + ".json")).read_text())
            groups = validate(PREVIOUS / (name + ".gz"), data)
            self.assertEqual(sum(map(len, groups.values())), 252)
            self.assertEqual(summarize(groups["native", False, False])[:4], totals)
            self.assertEqual(summarize(groups["tonic", False, False])[:4], control)


if __name__ == "__main__":
    unittest.main()
