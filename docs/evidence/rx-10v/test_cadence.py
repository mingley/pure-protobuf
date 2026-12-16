"""Synthetic and archived RX-10v controls. No sockets or timings."""
from collections import Counter
from contextlib import redirect_stdout
import gzip
import io
from itertools import pairwise, permutations
import json
from pathlib import Path
import sys
import tempfile
import unittest

import cadence as c
import results

sys.path.insert(0, "docs/evidence/rx-10s")
from test_fixed import launch as template
sys.path.pop(0)


def sample(job, i=0, rejected=0, missing=0):
    n, rate, cmds = c.commands(job)
    sent = n - rejected - missing
    row = template(job[:4], rejected=rejected)
    start = i*10**9
    row.update(job=job, commands=cmds, clocks_ns=[start, start+1, start+10**9-2, start+10**9-1],
               client_exit=int(sent != n))
    row["ready"]["event_interval"] = str(job[-1])
    m = row["metrics"]
    m.update(offered_rpcs=n-missing, dispatched_rpcs=sent, attempted_rpcs=sent, completed_rpcs=sent,
             successful_rpcs=sent, first_response_samples=sent, duration_nanos=n*(10**9//rate),
             throughput_qps=sent*rate/n)
    if missing:
        m["first_unoffered_ns"] = (n-missing)*(10**9//rate)
    for k in (c.replay.FIRST, c.replay.DONE, c.replay.SERVICE):
        m[k]["histogram"].update(total_count=sent, buckets=[dict(count=sent)])
    return row


class Controls(unittest.TestCase):
    def test_balance_and_fixed_client(self):
        jobs = list(c.schedule())
        self.assertEqual(len(jobs), 64)
        self.assertEqual(sum(c.commands(j)[0] for j in jobs), 4608)
        for cell in c.f.CASES:
            group = [j for j in jobs if tuple(j[1:3]) == cell]
            orders = [[tuple(j[3:]) for j in group if j[0] == b] for b in range(4)]
            for column in zip(*orders, strict=True):
                self.assertCountEqual(column, c.ARMS)
            self.assertEqual(Counter(p for row in orders for p in pairwise(row)),
                             Counter(permutations(c.ARMS, 2)))
            self.assertEqual(len({tuple(c.commands(j)[2][1]) for j in group}), 1)
            for job in group:
                n, rate, (server, client) = c.commands(job)
                self.assertEqual((n, rate), (16, 50) if cell[1] else (128, 500))
                self.assertIn("--transport="+job[3], server)
                self.assertIn("--transport=native", client)
                self.assertIn("--codec=prost", client)
                self.assertFalse(any(arg.startswith("--trace") for arg in client))

    def test_count_all_and_exclude_losses(self):
        job = next(c.schedule())
        row = c.check(sample(job, rejected=1, missing=2), job)
        self.assertEqual((row["offered"], row["ok"], row["rejected"], row["missing"]), (126,125,1,2))
        self.assertFalse(row["complete"])
        self.assertNotIn("first_us", row)
        self.assertTrue(c.check(sample(job), job)["within_max"])
        for mutate in (
            lambda r: r.update(wire={}),
            lambda r: r["ready"].update(event_interval="16"),
            lambda r: r["commands"][1].append("--trace-offers=128"),
            lambda r: r["metrics"].update(offer_trace={}),
            lambda r: r["metrics"].update(completed_rpcs=127),
            lambda r: r["metrics"].update(queue_overflows=False),
            lambda r: r["metrics"].update(first_response_samples=127),
            lambda r: r["metrics"]["scheduling_lag_nanos"].update(max=10.0),
            lambda r: r["metrics"][c.replay.FIRST]["histogram"].update(total_count=127),
            lambda r: r["clocks_ns"].__setitem__(2, 1000),
        ):
            bad = sample(job)
            mutate(bad)
            with self.assertRaises(ValueError):
                c.check(bad, job)

    def test_invalidates_entire_cell(self):
        cpu = dict(nr_throttled=0, throttled_usec=0)
        rows = [dict(c.header("a"*64), start=cpu), *(sample(j,i) for i,j in enumerate(c.schedule())),
                dict(end=cpu.copy())]
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)/"test.gz"

            def holds():
                with gzip.open(path,"wt") as log:
                    for row in rows:
                        print(json.dumps(row), file=log)
                output = io.StringIO()
                with redirect_stdout(output):
                    c.report(path, "a"*64)
                return output.getvalue().count("HOLD")

            self.assertEqual(holds(), 0)
            rows[1]["metrics"]["scheduling_lag_nanos"]["max"] = 11
            self.assertEqual(holds(), 1)
            m = rows[5]["metrics"]
            m.update(duration_nanos=m["duration_nanos"]*2, throughput_qps=m["throughput_qps"]/2)
            self.assertEqual(holds(), 2)
            rows[-1]["end"]["nr_throttled"] = 1
            self.assertEqual(holds(), 4)
            with self.assertRaises(ValueError):
                c.load(path, "b"*64)
            rows[2] = rows[1]
            with self.assertRaises(ValueError):
                holds()

    def test_closed_controls(self):
        with gzip.open(Path(__file__).with_name("closed1.gz"), "rt") as log:
            next(log)
            row = json.loads(next(log))
        job = next(c.schedule())
        self.assertEqual(c.check(row, job, closed=True)["ok"], 2048)
        m = row["metrics"]
        for mapping, key, value in [
            (m, "scheduling_lag_nanos", dict(max=1, p50=0, p99=0)),
            (m, "failed_rpcs", 1),
            (m, "duration_nanos", float(m["duration_nanos"])),
            (m[c.replay.FIRST], "max_nanos", m[c.replay.DONE]["max_nanos"]+1),
            (row, "server_cpu_us", 0),
            (row["ready"], "event_interval", "16"),
        ]:
            old, mapping[key] = mapping[key], value
            with self.subTest(key=key), self.assertRaises(ValueError):
                c.check(row, job, closed=True)
            mapping[key] = old
        with self.assertRaises(ValueError):
            c.check(row, job, row["clocks_ns"][1], closed=True)

    def test_identical_repeat_is_not_a_second_measurement(self):
        base = Path(__file__).resolve().parent
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ("fixed1", "closed1", "closed2", "fixed2"):
                source = "closed1" if name == "closed2" else name
                (root / (name+".gz")).write_bytes((base / (source+".gz")).read_bytes())
            with self.assertRaisesRegex(ValueError, "overlap"):
                list(results.captures(root, results.SHA))

    def test_pinned_replay(self):
        root = Path(__file__).resolve().parent
        logs = list(results.captures(root, results.SHA))
        checks = []
        for name, cells, count, us in logs:
            rows = [r for arms in cells.values() for group in arms.values() for r in group]
            self.assertEqual(len(rows), 64)
            self.assertEqual((count, us), (0, 0))
            if name.startswith("closed"):
                self.assertEqual(sum(r["ok"] for r in rows), 67584)
            else:
                self.assertEqual(sum(r["offered"] for r in rows), 4608)
                self.assertEqual(sum(r["rejected"] for r in rows), 18 if name == "fixed1" else 12)
                checks.append({k for k,v in cells.items() if c.eligible(v, count, us)})
        self.assertFalse(set.intersection(*checks))


if __name__ == "__main__":
    unittest.main()
