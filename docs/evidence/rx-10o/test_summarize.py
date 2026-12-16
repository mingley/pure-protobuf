"""Offline end-to-end synthetic export, replay and failed-control checks."""
import contextlib
import gzip
import io
import json
from pathlib import Path
import tempfile
import unittest

from run import FIRST, TOTAL, PIN, commands, schedule
from summarize import COLUMNS, attribution, compact, export, report, server_pairs, unpack, validate
from test_pair import trace


def fixture(job):
    ready = dict(transport=job[2], response_channel_depth=str(job[1]), compression="identity",
                 payload_pattern="zero", payload_validation="length-only", private="do not retain")
    m = dict(payload_request_bytes=1024, payload_response_bytes=1024, payload_pattern="zero",
             payload_validation="length-only", duration_nanos=100000, throughput_qps=10000,
             attempted_rpcs=1, successful_rpcs=1, offered_rpcs=1, dispatched_rpcs=1,
             completed_rpcs=1, failed_rpcs=0, timeouts=0, queue_overflows=0, unstarted_rpcs=0,
             unfinished_rpcs=0, first_response_samples=1, status_errors={})
    m[FIRST] = dict(samples=1, p50_nanos=72, p99_nanos=72)
    m[TOTAL] = dict(samples=1, p50_nanos=86, p99_nanos=86)
    row = dict(job=job, commands=commands(job, 1), metrics=m, ready=ready)
    if job[3] == "trace":
        row["raw"] = trace(job[2] == "native")
    return row


class TestSummary(unittest.TestCase):
    def test_match_server_runs_and_ratio_direction(self):
        a = dict(job=[0, 1, "native", "stock"], latency=[1, 2, 3, 4], qps=6)
        b = dict(job=[0, 1, "tonic", "stock"], latency=[1, 3, 4, 8], qps=4)
        self.assertEqual(server_pairs([a], [b]), [(1.5, 2.0, 1.5)])
        for job in ([1, 1, "tonic", "stock"], [0, 8, "tonic", "stock"],
                    [0, 1, "tonic", "repeat"], [0, 1, "native", "stock"]):
            with self.assertRaises(ValueError):
                server_pairs([a], [dict(b, job=job)])

    def test_paired_export(self):
        hashes = {k: str(i)*64 for i, k in enumerate(("stock", "obs", "socket.so"))}
        raw = [dict(pin=PIN, hashes=hashes, workers=2, count=1, blocks=1, trace_only=False,
                    cpus=[0], begin=dict(nr_throttled=3))]
        raw.extend(fixture(j) for j in schedule(1, False))
        raw.append(dict(end=dict(nr_throttled=4)))
        with tempfile.TemporaryDirectory() as d:
            src, dst = (Path(d) / s for s in ("raw.gz", "small.gz"))
            src.write_bytes(gzip.compress("".join(json.dumps(r)+"\n" for r in raw).encode()))
            export(src, dst)
            body = gzip.decompress(dst.read_bytes())
            self.assertNotIn(b"do not retain", body)
            records = [json.loads(r) for r in body.splitlines()]
            groups, tails = validate(records)
            self.assertEqual(len(groups), 12)
            self.assertEqual(records[-1]["throttles"], 1)
            call, = tails[8, "native"]
            self.assertEqual((call["decoded"], call["frame_end"]), (72, 74))
            self.assertEqual(attribution(call)["client_min"], 0)
            self.assertEqual(attribution(call)["client_max"], 2)
            with contextlib.redirect_stdout(io.StringIO()) as text:
                report(dst)
            self.assertIn("repeat/stock", text.getvalue())
            self.assertIn("trace/stock", text.getvalue())
            with self.assertRaises(ValueError):
                validate(records[:2]+records[3:])

    def test_bad_raw_join_rejected(self):
        job = [0, 8, "native", "trace"]
        row = fixture(job)
        row["raw"]["clients"] = [[3, 10, 82, 96]]
        with self.assertRaises(ValueError):
            compact(row, job, 1)

    def test_tail_and_native_only_controls(self):
        job = [0, 8, "native", "trace"]
        row = compact(fixture(job), job, 1)
        row.update(joined=101, ok=101, qps=1010000, boundary=[5, 72], deferred=3, tail_deferred=1)
        second = row["tail"][0].copy()
        second[0] = 3
        row["tail"].append(second)
        for name, value in dict(exhausted=16, poll_end=17, dispatch=17, resumed=18, polls=2, active_ns=19).items():
            second[COLUMNS.index(name)] = value
        self.assertEqual(len(unpack(row, job, 101)), 2)
        for change in (dict(deferred=0), dict(tail_deferred=0), dict(boundary=[5, 73]),
                       dict(tail=row["tail"][::-1]), dict(tail=[second, second])):
            with self.assertRaises(ValueError):
                unpack({**row, **change}, job, 101)
        tonic = [0, 8, "tonic", "trace"]
        changed = compact(fixture(tonic), tonic, 1)
        self.assertIsNone(changed["deferred"])
        with self.assertRaises(ValueError):
            unpack({**changed, "deferred": 0}, tonic, 1)


if __name__ == "__main__":
    unittest.main()
