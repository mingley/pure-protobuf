"""Offline controls. Run from the repository root with Python 3.11+."""
from collections import Counter
import gzip
from itertools import permutations
import json
from pathlib import Path
import tempfile
import unittest

import screen as s


def example():
    job = [0, 1, 10, "trial"]
    n, _, cmds = s.commands(job, "writes")
    ready = dict(transport="native", compression="identity", response_channel_depth="1", reply_gap_ms="10")
    body = dict(payload_pattern="noise", payload_validation="full-body", payload_seed=7,
                payload_request_bytes=1024, payload_response_bytes=1024)
    ready.update({k: str(v) for k, v in body.items()})
    m = dict(body, attempted_rpcs=n, dispatched_rpcs=n, offered_rpcs=n, completed_rpcs=n,
             successful_rpcs=n, failed_rpcs=0, timeouts=0, queue_overflows=0, unstarted_rpcs=0,
             unfinished_rpcs=0, status_errors={}, first_response_samples=n,
             duration_nanos=10**9, throughput_qps=n)
    for key in (*s.DIST, "service_latency_nanos"):
        m[key] = dict(samples=n, p50=3, p99=5)
    frames = []
    for sid in range(1, 2*n, 2):
        frames += [[sid, 1, 1, 4], [sid, 4*s.pair.MESSAGE, 0, 0], [sid, 1, 1, 5]]
    size = sum(9+r[1] for r in frames)
    wire = dict(frames=frames, calls=[[2, 3, 0, size, size, 1, 0, 1, len(frames)]], bytes=size)
    return dict(job=job, commands=cmds, ready=ready, metrics=m, client_exit=0, wire=wire)


class Controls(unittest.TestCase):
    def test_order_and_shapes(self):
        jobs = list(s.schedule())
        self.assertEqual(len(jobs), 64)
        for depth, gap in s.CASES:
            rows = [[arm for i, d, g, arm in jobs if (d, g, i) == (depth, gap, b)] for b in range(4)]
            self.assertEqual(Counter(pair for row in rows for pair in zip(row, row[1:])),
                             Counter(permutations(s.ARMS, 2)))
            for col in zip(*rows, strict=True):
                self.assertEqual(set(col), set(s.ARMS))
        for mode in ("closed", "fixed", "writes"):
            for job in jobs:
                _, peer, (server, client) = s.commands(job, mode)
                self.assertEqual(peer, "tonic" if job[3] == "tonic" else "native")
                self.assertIn("--transport=native", client)
                self.assertIn("--stream-msgs=4", client)
                self.assertIn("--payload-pattern=noise", client)
                self.assertIn("--payload-pattern=noise", server)
                self.assertEqual("--distribution=constant" in client, mode == "fixed")

    def test_fixed_replay_and_reject_duplicate_job(self):
        header = dict(hashes={name: f"{i:064x}" for i, name in enumerate(s.FILES)},
                      server=s.SERVER, client=s.CLIENT, workers=2, cpus=[0],
                      mode="fixed", start={"nr_throttled": 2})
        rows = [header]
        for job in s.schedule():
            n, peer, cmds = s.commands(job, "fixed")
            row = example()
            del row["wire"]
            row.update(job=job, commands=cmds)
            row["ready"].update(response_channel_depth=str(job[1]), transport=peer)
            if not job[2]:
                del row["ready"]["reply_gap_ms"]
            m = row["metrics"]
            m.update(attempted_rpcs=n, dispatched_rpcs=n, offered_rpcs=n, completed_rpcs=n,
                     successful_rpcs=n, first_response_samples=n, throughput_qps=n)
            for key in (*s.DIST, "service_latency_nanos"):
                m[key]["samples"] = n
            rows.append(row)
        rows.append(dict(end={"nr_throttled": 3}))
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "rates.gz"

            def save():
                with gzip.open(path, "wt") as out:
                    for row in rows:
                        print(json.dumps(row), file=out)

            save()
            _, cells, count, throttles = s.load(path)
            self.assertEqual((count, throttles), (17408, 1))
            self.assertEqual(len(cells[1, 10]["repeat"]), 4)
            rows[2] = rows[1]
            save()
            with self.assertRaises(ValueError):
                s.load(path)

    def test_write_shape(self):
        row = example()
        result = s.check(row, row["job"], "writes")
        self.assertEqual(result, dict(writes=1/32, data_frames=1, multiple=1))
        row["wire"]["frames"][1][1] -= 1
        row["wire"]["frames"][4][1] += 1
        with self.assertRaises(ValueError):
            s.check(row, row["job"], "writes")

    def test_reject_wrong_endpoint_and_failures(self):
        for change in [
            lambda r: r.update(client_exit=1),
            lambda r: r["commands"][1].remove("--stream-msgs=4"),
            lambda r: r["ready"].update(response_channel_depth="8"),
            lambda r: r["ready"].update(payload_validation="length-only"),
            lambda r: r["ready"].update(transport="tonic"),
            lambda r: r["metrics"].update(status_errors={"CANCELLED": 1}),
            lambda r: r["metrics"].update(queue_overflows=1),
            lambda r: r["metrics"].update(successful_rpcs=31),
            lambda r: r["metrics"].update(first_response_samples=31),
            lambda r: r["metrics"].update(throughput_qps=33),
            lambda r: r["metrics"][s.run.FIRST].update(p99=6),
        ]:
            row = example()
            change(row)
            with self.assertRaises(ValueError):
                s.check(row, row["job"], "writes")


if __name__ == "__main__":
    unittest.main()
