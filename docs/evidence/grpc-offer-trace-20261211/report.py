"""Reconcile every diagnostic offer and group rejections by outstanding task starts."""

import argparse
import gzip
import heapq
import json
from pathlib import Path

from capture import HERE, digest, jobs

BINARY = "5649381bf302eb5f8b3a7e68df15b6bb9b5ba154b60ce3d94c04461da4ee3449"
DRIVER = "8aa58c25fa286b7bbff558871f58a17a35e3f525f08381b5a590aef4f9e64bd6"


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def analyze(rows, cap, period, duration):
    # Previous admissions whose first poll was later than the pre-check timestamp.
    # Entries leave this heap at task start, not at RPC completion.
    starts = []
    previous = 0
    none = mixed = full = 0
    intervals = []
    late = []
    full_spans = []
    for i, row in enumerate(rows):
        due, now, start = row["scheduled_ns"], row["offered_ns"], row["task_start_ns"]
        check(due == i * period and max(due, previous) <= now <= duration, "invalid schedule or clock")
        if i:
            intervals.append(now - previous)
        previous = now
        late.append(now - due)
        while starts and starts[0][0] <= now:
            heapq.heappop(starts)
        check(len(starts) <= cap, "too many outstanding starts")
        check(0 <= row["permits_before"] <= cap, "permit range")
        if row["admitted"]:
            check(start is not None and now <= start <= duration, "missing or out-of-order start")
            heapq.heappush(starts, (start, now, due))
        else:
            check(row["permits_before"] == 0 and start is None, "invalid rejection")
            if not starts:
                none += 1
            elif len(starts) == cap:
                full += 1
                _, first, scheduled = min(starts, key=lambda entry: entry[1:])
                full_spans.append((now - first, due - scheduled))
            else:
                mixed += 1

    def quantile(values, q):
        return sorted(values)[round((len(values) - 1) * q)]

    return (none, mixed, full, quantile(intervals, 0.50), quantile(intervals, 0.99), max(late),
            max((a for a, _ in full_spans), default=None),
            min((s for _, s in full_spans), default=None))


def verify(row, job):
    check(row["job"] == job, "missing or changed schedule slot")
    m, ready = row["metrics"], row["ready"]
    check(ready["transport"] == "tonic" and ready["response_channel_depth"] == "8" and
          ready["compression"] == "identity" and int(ready.get("reply_gap_ms", 0)) == job["gap_ms"],
          "wrong peer")
    for k, value in dict(payload_pattern="noise", payload_validation="full-body", payload_seed=7,
                         payload_request_bytes=1024, payload_response_bytes=1024).items():
        check(m[k] == value and ready[k] == str(value), "payload mismatch")
    count, ok, rejects = job["count"], m["successful_rpcs"], m["queue_overflows"]
    check(m["warmup_successful_rpcs"] == 32 and count == m["offered_rpcs"] == ok + rejects,
          "offered population")
    check(m["attempted_rpcs"] == m["completed_rpcs"] == m["dispatched_rpcs"] ==
          m["first_response_samples"] == ok > 0, "admission counts")
    for key in ("first_response_latency_nanos", "e2e_latency_nanos"):
        check(m[key]["histogram"]["total_count"] == ok and
              m[key]["max_nanos"] <= m["duration_nanos"], "latency population or duration")
    check(m["failed_rpcs"] == m["timeouts"] == m["unfinished_rpcs"] == 0 and
          m["unstarted_rpcs"] == rejects and row["exit"] == int(rejects > 0) and
          m["status_errors"] == ({"QUEUE_OVERFLOW": rejects} if rejects else {}), "RPC outcome")
    trace = m["offer_trace"]
    check(len(trace["offers"]) == trace["limit"] == count and trace["omitted"] == 0 and
          trace["max_in_flight"] == 32, "incomplete trace or different cap")
    result = analyze(trace["offers"], 32, 1_000_000_000 // job["rate"], m["duration_nanos"])
    check(sum(result[:3]) == rejects, "trace disagrees with rejection count")
    return (job["block"], job["role"], job["rate"], job["gap_ms"], ok, rejects, *result)


def replay(data, binary=BINARY, driver=DRIVER):
    check(data["binary"] == binary and data["driver"] == driver, "binary or driver changed")
    expected = list(jobs())
    check(len(data["cells"]) == len(expected), "incomplete run")
    return [verify(row, job) for row, job in zip(data["cells"], expected)]


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--input", type=Path, default=HERE / "offers.json.gz")
    p.add_argument("--binary", type=Path, help="pin a local rebuild and the local capture script")
    args = p.parse_args()
    data = json.loads(gzip.decompress(args.input.read_bytes()))
    pins = (digest(args.binary), digest(HERE / "capture.py")) if args.binary else ()
    results = replay(data, *pins)
    print("block client rate gap_ms success rejected pending_0 pending_1_31 pending_32 "
          "interval_p50_ns interval_p99_ns max_offer_lag_ns full_max_span_ns full_min_scheduled_span_ns")
    for result in results:
        print(*result)


if __name__ == "__main__":
    main()
