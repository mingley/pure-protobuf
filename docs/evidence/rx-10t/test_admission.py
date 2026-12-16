"""Synthetic checks for RX-10t. No server or client is started."""
from copy import deepcopy
import sys
import unittest

import admission
import diagnose as d

sys.path.insert(0, str(d.CONTROL))
import test_fixed
from test_offers import fixture
sys.path.pop(0)


def traced(job):
    row = test_fixed.launch(job)
    n, rate, _, cmds = admission.commands(job, False)
    row["commands"] = cmds
    m = row["metrics"]
    events = []
    for i in range(n):
        due = i*(10**9//rate)
        events.append(dict(scheduled_ns=due, offered_ns=due+5, permits_before=8,
                           admitted=True, task_start_ns=due+10, task_finish_ns=due+100,
                           outcome="success"))
    m["scheduling_lag_nanos"] = dict(p50=10, p99=10, max=10)
    m["offer_trace"] = dict(limit=n, max_in_flight=8, offers=events, omitted=0)
    for key,t in ((d.replay.FIRST, 50), (d.replay.DONE, 100), (d.replay.SERVICE, 90)):
        m[key].update(p50_nanos=t, p99_nanos=t, max_nanos=t)
    return row


class Admissions(unittest.TestCase):
    def test_exact_schedule_and_clocks(self):
        jobs = list(d.fixed.schedule())
        self.assertEqual(len(jobs), 72)
        total = 0
        for job in jobs:
            n, rate, _, commands = d.fixed.commands(job, False)
            _, _, _, observed = admission.commands(job, False)
            self.assertEqual(observed, [commands[0], [*commands[1], f"--trace-offers={n}"]])
            self.assertEqual((n,rate), (64,50) if job[2] else (640,500))
            total += n
        self.assertEqual(total, 25344)
        for job in (jobs[0], jobs[3]):
            stats, events = d.check(traced(job), job)
            self.assertTrue(stats["complete"])
            self.assertEqual(len(events), stats["ok"])
            self.assertEqual(events[-1]["due_to_offer"], 5)
            self.assertEqual(events[-1]["offer_to_start"], 5)
            self.assertEqual(events[-1]["active_ns"], 90)
            self.assertEqual(events[-1]["end_to_end"], 100)

    def test_rejections_and_time_bounds(self):
        m = fixture(True)
        rows = m["offer_trace"]["offers"]
        rows[0]["task_start_ns"] = 19_500_000
        rows.append(dict(rows[-1], scheduled_ns=18_000_000, offered_ns=18_000_100))
        m["offer_trace"]["limit"] = m["offered_rpcs"] = 10
        m["unstarted_rpcs"] = m["queue_overflows"] = m["status_errors"]["QUEUE_OVERFLOW"] = 2
        m["scheduling_lag_nanos"].update(max=19_500_000,p99=19_500_000)
        first, last = d.timeline(m, 10, 500)[-2:]
        for r in (first,last):
            self.assertFalse(r["admitted"])
            self.assertEqual((r["pending"],r["active"]), (1,7))
            self.assertNotIn("active_ns", r)
        self.assertEqual((first["pending_min"],first["active_min"],first["unknown"]), (1,7,0))
        self.assertEqual((last["pending_min"],last["active_min"],last["unknown"]), (0,0,8))
        # A zero-free snapshot does not imply rejection. Release can race acquisition.
        accepted = d.timeline(fixture(False), 9, 500)[-1]
        self.assertTrue(accepted["admitted"])
        self.assertEqual(accepted["free"], 0)

    def test_corrupt_job_and_missing_event(self):
        job = next(d.fixed.schedule())
        original = traced(job)
        for change in [
            lambda r:r["commands"][1].pop(),
            lambda r:r.update(wire={}),
            lambda r:r["ready"].update(transport="tonic"),
            lambda r:r["metrics"]["offer_trace"].update(omitted=1),
            lambda r:r["metrics"]["offer_trace"]["offers"].pop(),
            lambda r:r["metrics"]["offer_trace"]["offers"][0].update(offered_ns=11),
            lambda r:r["metrics"]["offer_trace"]["offers"][0].update(task_finish_ns=9),
            lambda r:r["metrics"]["offer_trace"]["offers"][0].update(permits_before=7),
            lambda r:r["metrics"]["scheduling_lag_nanos"].update(max=11),
            lambda r:r["metrics"][d.replay.SERVICE].update(p99_nanos=99),
            lambda r:r["metrics"].update(first_response_samples=1),
        ]:
            row = deepcopy(original)
            change(row)
            with self.assertRaises(ValueError):
                d.check(row,job)

    def test_no_filtering_bad_blocks(self):
        entry = dict(complete=True, within_max=True, qps=500)
        arms = {a:[entry.copy() for _ in range(6)] for a in d.fixed.ARMS}
        self.assertTrue(d.eligible(arms, 0))
        self.assertFalse(d.eligible(arms, 1))
        for field, value in (("complete",False), ("within_max",False), ("qps",487)):
            bad = deepcopy(arms)
            bad["repeat"][5][field] = value
            self.assertFalse(d.eligible(bad, 0))


if __name__ == "__main__":
    unittest.main()
