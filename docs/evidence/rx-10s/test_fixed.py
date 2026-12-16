"""Validate the design and replay logic without running any measurements."""
from collections import Counter
from contextlib import redirect_stdout
import gzip
import io
import itertools
import json
from pathlib import Path
import tempfile
import unittest

import fixed as f
import replay


def launch(job, late=False, rejected=0):
    n, rate, peer, cmds = f.commands(job, False)
    ok = n-rejected
    body = dict(payload_pattern="noise", payload_seed=7, payload_validation="full-body",
                payload_request_bytes=1024, payload_response_bytes=1024)
    ready = dict(transport=peer, response_channel_depth=str(job[1]), compression="identity")
    ready.update({k: str(v) for k, v in body.items()})
    if job[2]:
        ready.update(reply_gap_ms=str(job[2]))
    m = dict(body, attempted_rpcs=ok, offered_rpcs=n, dispatched_rpcs=ok,
             completed_rpcs=ok, successful_rpcs=ok, failed_rpcs=0,
             first_response_samples=ok, queue_overflows=rejected, timeouts=0,
             unstarted_rpcs=rejected, unfinished_rpcs=0,
             status_errors={"QUEUE_OVERFLOW": rejected} if rejected else {},
             throughput_qps=ok*rate/n, duration_nanos=n*(10**9//rate),
             scheduling_lag_nanos=dict(p50=8, p99=10, max=11 if late else 10))
    for k in (replay.FIRST, replay.SERVICE, replay.DONE):
        m[k] = dict(unit="nanoseconds", min_nanos=30, p50_nanos=100, p99_nanos=140, max_nanos=150,
                    histogram=dict(unit="nanoseconds", total_count=ok, buckets=[dict(count=ok)]))
    return dict(job=job, commands=cmds, metrics=m, ready=ready, client_exit=int(rejected > 0),
                server_cpu_us=2000, client_cpu_us=3000)


class Design(unittest.TestCase):
    def test_permutations_and_rates(self):
        jobs = list(f.schedule())
        self.assertEqual(len(jobs), 72)
        for depth, gap in f.CASES:
            orders = [tuple(a for i,d,g,a in jobs if (i,d,g)==(b,depth,gap)) for b in range(6)]
            self.assertEqual(Counter(orders), Counter(itertools.permutations(f.ARMS)))
        for writes, total in [(True,5184), (False,25344)]:
            self.assertEqual(sum(f.commands(j,writes)[0] for j in jobs), total)
            for job in jobs:
                n, rate, _, (_,client) = f.commands(job,writes)
                self.assertEqual(rate, 50 if job[2] else 500)
                self.assertEqual(f"--trace-offers={n}" in client, writes)
                self.assertIn("--transport=native", client)
                self.assertIn("--max-in-flight=8", client)
                self.assertIn("--stream-msgs=4", client)

    def test_accounting_and_late_rpcs(self):
        job = next(f.schedule())
        self.assertTrue(replay.check(launch(job), job, False)["within_max"])
        self.assertFalse(replay.check(launch(job,late=True), job, False)["within_max"])
        result = replay.check(launch(job,rejected=1), job, False)
        self.assertEqual(result["rejected"], 1)
        self.assertFalse(result["complete"])
        self.assertNotIn("first", result)
        for change in [
            lambda r:r.update(client_exit=1),
            lambda r:r.update(server_cpu_us=0),
            lambda r:r.update(wire={}),
            lambda r:r["commands"][1].remove("--rate=500"),
            lambda r:r["ready"].update(response_channel_depth="8"),
            lambda r:r["metrics"].update(queue_overflows=1),
            lambda r:r["metrics"].update(status_errors={"UNAVAILABLE":1}),
            lambda r:r["metrics"].update(payload_validation="length-only"),
            lambda r:r["metrics"].update(throughput_qps=490),
            lambda r:r["metrics"].update(first_response_samples=639),
            lambda r:r["metrics"].update(first_unoffered_ns=0),
            lambda r:r["metrics"][replay.FIRST]["histogram"].update(total_count=0),
        ]:
            row = launch(job)
            change(row)
            with self.assertRaises(ValueError):
                replay.check(row, job, False)

    def test_writer_and_offer_validation(self):
        job = next(f.schedule())
        n, rate, _, commands = f.commands(job, True)
        row = launch(job)
        m = row["metrics"]
        row["commands"] = commands
        m.update(offered_rpcs=n, attempted_rpcs=n, dispatched_rpcs=n, completed_rpcs=n,
                 successful_rpcs=n, first_response_samples=n, duration_nanos=n*(10**9//rate),
                 scheduling_lag_nanos=dict(p50=10, p99=10, max=10))
        events = []
        frames = []
        for i in range(n):
            due = i*(10**9//rate)
            events.append(dict(scheduled_ns=due, offered_ns=due+5, permits_before=8,
                               admitted=True, task_start_ns=due+10, task_finish_ns=due+100,
                               outcome="success"))
            sid = 2*i+1
            frames.extend([[sid, 1, 1, 4], [sid, 4*f.screen.pair.MESSAGE, 0, 0], [sid, 1, 1, 5]])
        m["offer_trace"] = dict(limit=n, max_in_flight=8, omitted=0, offers=events)
        size = sum(9+frame[1] for frame in frames)
        row["wire"] = dict(bytes=size, calls=[[2, 3, 0, size, size, 1, 0, 1, len(frames)]], frames=frames)
        for k,d in ((replay.FIRST,50), (replay.DONE,100), (replay.SERVICE,90)):
            m[k].update(p50_nanos=d,p99_nanos=d,max_nanos=d)
            m[k]["histogram"].update(total_count=n, buckets=[dict(count=n)])
        result = replay.check(row, job, True)
        self.assertEqual((result["writes"], result["data"]), (1/n,1))
        self.assertNotIn("qps", result)
        frame = frames[1]
        frame[1] -= 1
        with self.assertRaises(ValueError):
            replay.check(row, job, True)
        frame[1] += 1
        events[0]["scheduled_ns"] += 1
        with self.assertRaises(ValueError):
            replay.check(row, job, True)

    def test_whole_cell_exclusion_and_duplicate(self):
        head = dict(pin=f.PIN, workers=2, stock=f.STOCK, client_cpus=f.CLIENT_CPUS,
                    server_cpus=f.SERVER_CPUS, mode="timing", probe=None,
                    start={"nr_throttled":2})
        rows = [head, *(launch(job,late=i==1) for i,job in enumerate(f.schedule())),
                dict(end={"nr_throttled":2})]
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)/"cases.gz"

            def save():
                with gzip.open(path, "wt") as log:
                    for row in rows:
                        print(json.dumps(row), file=log)

            save()
            out = io.StringIO()
            with redirect_stdout(out):
                replay.report(path,False)
            self.assertEqual(out.getvalue().count("HOLD"), 1)
            rows[2] = rows[1]
            save()
            with self.assertRaises(ValueError):
                replay.load(path,False)


if __name__ == "__main__":
    unittest.main()
