"""Reconcile ready-task arrivals with the permit check, first poll and full run."""
import argparse
import csv
import gzip
import heapq
from itertools import batched
import json
from pathlib import Path
import sys

from admission import HERE, LIMIT, digest, jobs, sources, windows

check = windows.results.check
BUILD = "5e800612140de150b4097b271d019e52a88fc96532f83fb8a2355961567b5a67"


def quantiles(values):
    # Same positive round-to-nearest ranks as SchedulingLagNanos::from_samples.
    ordered = sorted(values)
    n = len(ordered) - 1
    return [ordered[int(q * n + 0.5)] for q in (0.50, 0.99, 1)]


def analyze(m):
    trace = m["offer_trace"]
    offers = trace["offers"]
    count, cap = m["requested_tasks"], m["max_in_flight"]
    period, elapsed = 10**9 // int(m["rate"]), m["elapsed_nanos"]
    omitted = count - len(offers)
    check(trace["limit"] == len(offers) == min(count, LIMIT) and trace["omitted"] == omitted
          and trace["max_in_flight"] == cap, "trace coverage")

    previous, pre, post, misses, pending = 0, [], [], [], []
    lower, upper = [], []
    for i, o in enumerate(offers):
        due, at, free = o["scheduled_ns"], o["offered_ns"], o["permits_before"]
        start, finish = o["task_start_ns"], o["task_finish_ns"]
        check(due == i * period and max(due, previous) <= at <= elapsed, "offer timing")
        check(0 <= free <= cap, "permit snapshot")
        # Count only earlier admissions still awaiting their first poll at 'at'.
        while pending and pending[0] <= at:
            heapq.heappop(pending)
        if o["admitted"] is True:
            # A worker may release a permit between the snapshot and acquisition.
            check(o["outcome"] == "success" and start is not None and finish is not None
                  and at <= start <= finish <= elapsed, "task outcome or timing")
            heapq.heappush(pending, start)
            pre.append(at - due)
            post.append(start - at)
            lower.append(start - due)
            upper.append(start - due)
        else:
            check(o["admitted"] is False and o["outcome"] == "rejected" and free == 0
                  and start is None and finish is None, "permit rejection")
            misses.append(dict(index=i, pre_ns=at - due, pending=len(pending),
                               next_due=i + 1 < count and at >= due + period))
            # The rejection sample is taken after the callback, before the next offer.
            lower.append(at - due)
            upper.append((offers[i + 1]["offered_ns"] if i + 1 < len(offers) else elapsed) - due)
        previous = at

    unseen = m["rejected_tasks"] - len(misses)
    check(0 <= unseen <= omitted and m["completed_tasks"] - len(pre) == omitted - unseen,
          "unobserved outcomes")
    # Unknown suffix samples have only the schedule and elapsed time as bounds.
    lower.extend([0] * omitted)
    upper.extend(elapsed - i * period for i in range(len(offers), count))
    lag = m["scheduling_lag_nanos"]
    for k, lo, hi in zip(("p50", "p99", "max"), quantiles(lower), quantiles(upper), strict=True):
        check(lo <= lag[k] <= hi, "full-run lag outside trace bounds")
    summary = dict(observed=len(offers), observed_ok=len(pre), observed_rejected=len(misses),
                   unseen_ok=omitted - unseen, unseen_rejected=unseen,
                   missed_next_due=sum(r["next_due"] for r in misses),
                   missed_all_pending=sum(r["pending"] == cap for r in misses),
                   pre_late=sum(x >= period for x in pre),
                   post_only_late=sum(x < period <= x + y for x, y in zip(pre, post, strict=True)))
    for name, values in (("pre", pre), ("post", post)):
        if values:
            summary[name + "50_ns"], summary[name + "99_ns"], summary[name + "_max_ns"] = quantiles(values)
    return summary, misses


def replay(data, build=BUILD):
    check(data["binary"] == build and data["sources"] == sources() and data["workers"] == 2,
          "binary, sources or worker count")
    # Reuse the untraced control checks, including continuous child accounting.
    cells = data["cells"]
    controls = [dict(c, metrics={k: v for k, v in c["metrics"].items() if k != "offer_trace"})
                for c in cells]
    rows, misses = [], []
    for c, row in zip(cells, windows.results.verify_rows(controls, jobs()), strict=True):
        m = c["metrics"]
        check(("offer_trace" in m) == (row["arm"] == "trace"), "trace mode")
        counts = dict(block=row["block"], rate=row["rate"], count=m["offered_tasks"])
        fields = {k: v for k, v in row.items() if k.startswith(("client_", "lag")) and v is not None}
        rows.append(dict(counts, arm=row["arm"], completed=row["completed"],
                         rejected=row["rejected"], **fields))
        if row["arm"] == "trace":
            stats, rejected = analyze(m)
            rows[-1].update(stats)
            misses.extend(dict(counts, **event) for event in rejected)
    return rows, misses


def paired(rows):
    for group in batched(rows, 2):
        plain, trace = sorted(group, key=lambda x: x["arm"])
        if plain["completed"] != trace["completed"]:
            continue
        result = {k: plain[k] for k in ("block", "rate", "count", "completed")}
        result["first"] = group[0]["arm"]
        for k in ("client_cpu_us", "client_voluntary", "client_involuntary", "lag50_ns", "lag99_ns"):
            result[k + "_pct"] = 100 * (trace[k] / plain[k] - 1) if plain[k] else None
        yield result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, default=HERE / "cells.json.gz")
    parser.add_argument("--binary", type=Path, help="verify a new capture against the local driver")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--misses", action="store_true", help="show every recorded rejection")
    mode.add_argument("--matched", action="store_true", help="paired percent changes at equal admission")
    args = parser.parse_args()
    data = json.loads(gzip.decompress(args.input.read_bytes()))
    rows, misses = replay(data, digest(args.binary) if args.binary else BUILD)
    output = misses if args.misses else list(paired(rows)) if args.matched else rows
    if output:
        writer = csv.DictWriter(sys.stdout, fieldnames=dict.fromkeys(k for r in output for k in r))
        writer.writeheader()
        writer.writerows(output)
