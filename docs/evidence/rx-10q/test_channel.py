"""Offline tests for the extended RX-10o server snapshot and replay."""
from copy import deepcopy
import gzip
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import channel
from channel import compact, intervals, run, validate
import test_pair
from test_summarize import fixture


def sample(job):
    row = fixture(job)
    if job[3] == "trace":
        # Absolute ns. Producer at 36, HEADERS submitted at 40, first
        # HEADERS and first DATA payload writes at 70 and 74.
        row["raw"]["channel"] = [[1, 41, 73, 71, 72]]
    return row


def archive():
    names = ("stock", "obs", "socket.so")
    yield dict(pin=run.PIN, workers=2, count=1, blocks=1, trace_only=False,
               hashes={k: str(i)*64 for i, k in enumerate(names)},
               cpus=[0], begin=dict(nr_throttled=4))
    yield from map(sample, run.schedule(1, False))
    yield dict(end=dict(nr_throttled=4))


class TestChannel(unittest.TestCase):
    def test_binary_snapshot(self):
        for native in (True, False):
            with patch.object(test_pair, "read", return_value=None) as reader:
                test_pair.trace(native)
            trace, budget, stages, client, n = reader.call_args.args
            with self.assertRaises(ValueError):
                channel.read(trace, budget, stages, client, n)
            payload = stages + channel.struct.pack("<4Q", 41, 73, 71, 72)
            raw = channel.read(trace, budget, payload, client, n)
            self.assertEqual(raw["channel"], [[1, 41, 73, 71, 72]])
            self.assertEqual(len(raw["streams"][0]), 35)
            calls = channel.join(raw, "native" if native else "tonic", n)
            self.assertEqual(calls[0]["data_start"], 74)

    def test_channel_id_missing_event_order_and_boolean(self):
        for peer in ("native", "tonic"):
            job = [0, 8, peer, "trace"]
            row = sample(job)
            compact(row, job, 1)  # The receiver can observe publication first.
            for change in ([], [[3, 41, 73, 71, 72]], [[1, 35, 73, 71, 72]],
                           [[1, 41, 40, 71, 72]], [[1, 41, 97, 71, 72]],
                           [[1, 41, 73, 0, 72]], [[1, 41, 73, 73, 72]],
                           [[1, 41, 73, 71, 75]], [[True, 41, 73, 71, 72]]):
                row["raw"]["channel"] = change
                with self.subTest(peer=peer, change=change), self.assertRaises(ValueError):
                    compact(row, job, 1)

    def test_intervals_clip_at_later_event(self):
        c = dict(producer=50, header_start=70, send_start=60, send_complete=80,
                 receive=90, data_submit=96, data_start=100, data_end=110)
        self.assertEqual(intervals(c), dict(gap=30, prepare=0, channel=20, to_submit=6,
                                            to_write=4, after_return=10, write_bound=40))
        self.assertEqual(intervals(dict(c, send_complete=92))["after_return"], 0)
        self.assertEqual(intervals(dict(c, header_start=100))["gap"], 0)
        for start in (35, 50, 60, 64, 80, 90, 93, 98, 100):
            t = intervals(dict(c, header_start=start))
            self.assertEqual(sum(t[k] for k in ("prepare", "channel", "to_submit", "to_write")),
                             t["gap"])
            self.assertLessEqual(t["after_return"], t["channel"])

    def test_poll_gaps_and_partial_first_frame(self):
        polls = [[0]*14 + [a, b, 1] for a, b in ((20, 40), (50, 56), (78, 91))]
        starts = [p[14] for p in polls]
        spans = channel.between_polls(polls, starts, 34, 81, 10)
        self.assertEqual(spans, [[30, 40], [46, 68]])
        self.assertEqual(channel.outside(dict(spans=spans, producer=13, header_start=35)), 27)
        self.assertFalse(channel.between_polls(polls, starts, 33, 35, 10))
        with self.assertRaises(ValueError):
            channel.between_polls(polls, starts, 43, 80, 10)
        for peer in ("native", "tonic"):
            job = [0, 8, peer, "trace"]
            item, = compact(sample(job), job, 1)["channel"]
            self.assertEqual(item[2], 900)
            self.assertEqual(item[3], [] if peer == "native" else None)

    def test_paired_export_and_mutations(self):
        with tempfile.TemporaryDirectory() as d:
            src, dst = (Path(d) / name for name in ("raw.gz", "small.gz"))
            with gzip.open(src, "wt") as f:
                for item in archive():
                    f.write(json.dumps(item) + "\n")
            channel.export(src, dst)
            rows = channel.load(dst)
        groups = validate(rows)
        self.assertEqual(len(groups), 4)
        call, = groups[1, "tonic", False, True]
        self.assertEqual(call["send_complete"], 63)
        self.assertEqual(intervals(call)["channel"], 1)
        for attr, value in (("channel", []), ("channel", [[3, [31, 63, 61, 62], 900, []]]),
                            ("channel", [[1, [31, 63, 61, 62], 0, []]]),
                            ("channel", [[1, [31, 63, 61, 62], 900, None]]),
                            ("channel", [[1, [31, 63, 61, 62], 900, [[61, 63]]]]),
                            ("ok", 0), ("job", [0, 1, "native", "trace"])):
            mutated = deepcopy(rows)
            next(r for r in mutated[1:-1] if r["job"][1:] == [8, "native", "trace"])[attr] = value
            with self.assertRaises(ValueError):
                validate(mutated)
        with self.assertRaises(ValueError):
            validate(rows[:2] + rows[3:])  # Missing untraced control.
        rows[1]["channel"] = []
        with self.assertRaises(ValueError):
            validate(rows)


if __name__ == "__main__":
    unittest.main()
