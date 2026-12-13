"""Split slow completions on their own clocks. Reject partial traces or failed RPCs."""

import argparse
import gzip
import json
import math
from pathlib import Path

from cases import DRIVER, HERE, capture, jobs
from report import analyze, check  # from the original offer trace driver directory

BINARY = "4f7c108affc0d79b56befc07d734be82fe9ee6649e136604e437e8fbe13ed8a2"
LIMIT_NS = 5_000_000


def pick(ordered, q):
    # Match Rust's nearest index, including rounding a half up.
    return ordered[math.floor((len(ordered) - 1) * q + 0.5)]


def reconcile(histogram, samples):
    ordered = sorted(samples)
    check(histogram["histogram"]["total_count"] == len(ordered), "wrong histogram count")
    for label, q in (("min", 0), ("p50", .50), ("p99", .99), ("max", 1)):
        check(histogram[label + "_nanos"] == pick(ordered, q), f"{label} mismatch")
    check(math.isclose(histogram["mean_nanos"], sum(samples) / len(samples),
                       rel_tol=1e-12), "mean mismatch")


def split(m):
    trace = m.get("offer_trace")
    check(trace and not trace["omitted"] and "first_unoffered_ns" not in m and
          len(trace["offers"]) == m["offered_rpcs"] <= trace["limit"], "need a complete trace")
    check(m["failed_rpcs"] == m["timeouts"] == m["unfinished_rpcs"] == 0,
          "inspect errors, timeouts and unfinished calls separately")
    calls = []
    misses = [0, 0, 0, 0]
    for row in trace["offers"]:
        due, offer, start = row["scheduled_ns"], row["offered_ns"], row["task_start_ns"]
        check("task_finish_ns" in row and "outcome" in row, "rebuild rpc-bench with completion tracing")
        end = row["task_finish_ns"]
        check(0 <= due <= offer <= m["duration_nanos"], "offer order")
        if not row["admitted"]:
            check(row["outcome"] == "rejected" and start is None and end is None, "bad rejection")
            continue
        check(row["outcome"] == "success" and start is not None and end is not None and
              offer <= start <= end <= m["duration_nanos"], "bad completion")
        calls.append((end - due, offer - due, start - offer, end - start))
        if offer - due > LIMIT_NS:
            misses[0] += 1
        elif start - due > LIMIT_NS:
            misses[1] += 1
        elif end - start > LIMIT_NS:
            misses[2] += 1
        elif end - due > LIMIT_NS:
            misses[3] += 1
    rejected = m["offered_rpcs"] - len(calls)
    check(len(calls) == m["successful_rpcs"] == m["completed_rpcs"] == m["dispatched_rpcs"] > 0
          and m["attempted_rpcs"] == len(calls) and rejected == m["queue_overflows"] == m["unstarted_rpcs"], "wrong population")
    check(m["status_errors"] == ({"QUEUE_OVERFLOW": rejected} if rejected else {}), "wrong errors")
    reconcile(m["e2e_latency_nanos"], [c[0] for c in calls])
    reconcile(m["service_latency_nanos"], [c[3] for c in calls])
    # Rejections record lag after the rejection callback, with another clock read.
    lag = m["scheduling_lag_nanos"]
    if not rejected:
        lags = sorted(c[1] + c[2] for c in calls)
        check((lag["p50"], lag["p99"], lag["max"]) ==
              (pick(lags, .5), pick(lags, .99), lags[-1]), "lag mismatch")
    calls.sort(key=lambda c: c[0])
    median = pick(calls, .5)[0]
    share = f'{100 * lag["p50"] / median:.1f}' if median else "undefined"
    return (len(calls), rejected, *misses, lag["p50"], median, share, *pick(calls, .99))


def replay(data, binary=BINARY):
    check(data["binary"] == binary and data["driver"] == DRIVER and
          data["cases"] == capture.digest(HERE / "cases.py"), "binary or script changed")
    results = []
    for row, job in zip(data["cells"], jobs(), strict=True):
        m, ready = row["metrics"], row["ready"]
        check(job == row["job"] and job["peer"] == ready["transport"] and
              int(ready.get("reply_gap_ms", 0)) == job["gap_ms"] and
              ready["response_channel_depth"] == "8" and ready["compression"] == "identity",
              "wrong workload")
        for k, v in dict(payload_validation="full-body", payload_pattern="noise", payload_seed=7,
                         payload_request_bytes=1024, payload_response_bytes=1024).items():
            check(m[k] == v and ready[k] == str(v), "wrong payload")
        check(m["warmup_successful_rpcs"] == 32 and job["count"] == m["offered_rpcs"] and
              m["first_response_samples"] == m["successful_rpcs"] and
              row["exit"] == int(m["queue_overflows"] > 0), "warmup, attempts or exit status")
        summary = split(m)
        trace = m["offer_trace"]
        check(trace["max_in_flight"] == 32, "wrong cap")
        analyze(trace["offers"], 32, 1_000_000_000 // job["rate"], m["duration_nanos"])
        results.append((job["block"], job["role"], job["peer"], *summary))
    return results


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, help="one complete trace from rpc-bench load")
    parser.add_argument("--input", type=Path, default=HERE / "cells.json.gz")
    parser.add_argument("--binary", type=Path, help="pin a new capture to this local binary")
    args = parser.parse_args()
    columns = ("ok rejected late_offer late_start long_rpc combined lag_p50_ns end_p50_ns "
               "lag_p50_pct end_p99_ns offer_delay_ns wait_for_start_ns after_start_ns")
    if args.report:
        try:
            result = split(json.loads(args.report.read_bytes()))
        except (KeyError, TypeError, ValueError) as error:
            parser.error(f"cannot analyze this load report ({error})")
        print(columns)
        print(*result)
    else:
        print("block client server", columns)
        batch = json.loads(gzip.decompress(args.input.read_bytes()))
        for result in replay(batch, capture.digest(args.binary) if args.binary else BINARY):
            print(*result)
