"""Synthetic observer replay. No network or benchmark build needed."""
import unittest

import offers


def fixture(reject):
    # Nine offers at 500/s. All eight permits are occupied when the ninth
    # offer arrives. One task has not yet started. A free-slot snapshot of
    # zero can still precede a successful acquisition.
    rows = []
    for i in range(9):
        due = i*2_000_000
        ok = i != 8 or not reject
        start, finish = (due+200, 25_000_000+i) if ok else (None, None)
        if i == 0:
            start = 17_000_000
        if i == 1 and not reject:
            finish = 16_000_150
        rows.append(dict(scheduled_ns=due, offered_ns=due+100, permits_before=8-i,
                         admitted=ok, task_start_ns=start, task_finish_ns=finish,
                         outcome="success" if ok else "rejected"))
    def dist(values):
        return dict(p50_nanos=offers.pick(values, 50), p99_nanos=max(values), max_nanos=max(values))
    def duration(key):
        return dist([r["task_finish_ns"]-r[key] for r in rows if r["admitted"]])
    n = 9-int(reject)
    return dict(offer_trace=dict(offers=rows, limit=9, omitted=0, max_in_flight=8),
                duration_nanos=26_000_000, offered_rpcs=9, completed_rpcs=n,
                successful_rpcs=n, attempted_rpcs=n, dispatched_rpcs=n,
                first_response_samples=n, failed_rpcs=0, timeouts=0, unfinished_rpcs=0,
                unstarted_rpcs=int(reject), queue_overflows=int(reject),
                status_errors={"QUEUE_OVERFLOW": 1} if reject else {},
                e2e_latency_nanos=duration("scheduled_ns"),
                service_latency_nanos=duration("task_start_ns"),
                scheduling_lag_nanos=dict(p50=200, p99=17_000_000, max=17_000_000))


class TestOffers(unittest.TestCase):
    def test_racing_permit_and_rejection(self):
        for reject in (False, True):
            result = offers.check(fixture(reject), 9, 500)
            self.assertEqual(result["peak_outstanding"], 8)
            self.assertEqual(result["offer_p99"], 100)
            self.assertEqual(result["start_p99"], 16_999_900)
            self.assertEqual(result["pending_rejects"], int(reject))
            self.assertEqual(result["rejected"], int(reject))

    def test_bad_event(self):
        for i, bad in ((3, dict(scheduled_ns=4)), (4, dict(permits_before=7)),
                       (7, dict(task_finish_ns=0)), (8, dict(task_start_ns=0)),
                       (8, dict(permits_before=1)), (8, dict(admitted=True))):
            m = fixture(True)
            m["offer_trace"]["offers"][i].update(bad)
            with self.assertRaises(ValueError):
                offers.check(m, 9, 500)

    def test_quantiles_and_coverage(self):
        self.assertEqual(offers.pick([1, 2], 50), 2)
        for key, field in [("e2e_latency_nanos", "p99_nanos"), ("service_latency_nanos", "max_nanos"),
                           ("scheduling_lag_nanos", "p50"), ("offer_trace", "omitted")]:
            m = fixture(False)
            m[key][field] += 1
            with self.assertRaises(ValueError):
                offers.check(m, 9, 500)


if __name__ == "__main__":
    unittest.main()
