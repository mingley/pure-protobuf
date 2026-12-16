"""Validate RX-10s. Keep unsuccessful offers and suppress unmatched comparisons."""
import argparse
from collections import defaultdict
import gzip
import json
import math
from pathlib import Path
from statistics import median

import fixed as f
from fixed import require, screen


FIRST, DONE = screen.DIST
SERVICE = "service_latency_nanos"
COSTS = ("client_cpu_us", "server_cpu_us")


def check_counts(row, n, rate):
    m = row["metrics"]
    fields = ("offered_rpcs", "dispatched_rpcs", "attempted_rpcs", "completed_rpcs", "successful_rpcs",
              "unstarted_rpcs", "unfinished_rpcs", "queue_overflows", "timeouts", "failed_rpcs",
              "first_response_samples", "duration_nanos")
    require(all(type(m[k]) is int and m[k] >= 0 for k in fields), "negative or missing counters")
    ok, offered, failed = m["successful_rpcs"], m["offered_rpcs"], m["failed_rpcs"]
    sent, rejected = m["dispatched_rpcs"], m["queue_overflows"]
    require(0 < offered <= n and sent == m["attempted_rpcs"] == ok + failed
            and offered == sent + m["unstarted_rpcs"] and m["unstarted_rpcs"] == rejected
            and sent == m["completed_rpcs"] + m["unfinished_rpcs"]
            and m["timeouts"] + m["unfinished_rpcs"] <= failed, "population")
    status = m["status_errors"]
    require(isinstance(status, dict) and all(type(v) is int and v > 0 for v in status.values())
            and status.get("QUEUE_OVERFLOW", 0) == rejected and sum(status.values()) == rejected + failed,
            "terminal statuses")
    require(("first_unoffered_ns" in m) == (offered < n), "unfinished offer schedule")
    if offered < n:
        require(m["first_unoffered_ns"] == offered*(10**9//rate), "omitted arrival offset")
    require(type(row["client_exit"]) is int and row["client_exit"] == int(ok != n), "exit code")
    require(m["duration_nanos"] >= (offered-1)*(10**9//rate) and m["duration_nanos"] > 0
            and math.isclose(m["throughput_qps"], ok*1e9/m["duration_nanos"]), "achieved rate")
    lag = m["scheduling_lag_nanos"]
    require(0 <= lag["p50"] <= lag["p99"] <= lag["max"] <= m["duration_nanos"], "dispatch lag")
    if ok == n:
        screen.run.F["BENCH"]["validate_metrics"](m)
    return ok == n


def distribution(m, key, n):
    d = m[key]
    h = d["histogram"]
    require(d["unit"] == h["unit"] == "nanoseconds"
            and h["total_count"] == n == sum(b["count"] for b in h["buckets"])
            and all(type(b["count"]) is int and b["count"] >= 0 for b in h["buckets"]),
            "incomplete histogram")
    require(0 < d["min_nanos"] <= d["p50_nanos"] <= d["p99_nanos"]
            <= d["max_nanos"] <= m["duration_nanos"], "latency range")


def check(row, job, writes):
    n, rate, peer, cmds = f.commands(job, writes)
    _, depth, gap, _ = job
    require(row["job"] == job and row["commands"] == cmds, "schedule or command changed")
    ready, m = row["ready"], row["metrics"]
    require(ready["transport"] == peer and ready["response_channel_depth"] == str(depth)
            and ready["compression"] == "identity"
            and ready.get("reply_gap_ms") == (str(gap) if gap else None), "server")
    require(all(type(row[k]) is int and row[k] > 0 for k in COSTS), "child CPU")
    payload = dict(payload_pattern="noise", payload_seed=7, payload_validation="full-body",
                   payload_request_bytes=1024, payload_response_bytes=1024)
    require(payload.items() <= m.items() and all(ready[k] == str(v) for k,v in payload.items()),
            "body verification")
    require(("wire" in row) == ("offer_trace" in m) == writes, "observer mix")
    complete = check_counts(row, n, rate)
    out = dict(offered=m["offered_rpcs"], ok=m["successful_rpcs"], rejected=m["queue_overflows"],
               failed=m["failed_rpcs"], missing=n-m["offered_rpcs"], complete=complete)
    out["over_window"] = m["scheduling_lag_nanos"]["max"] > 8*(10**9//rate)
    if writes:
        import offers
        if m["offered_rpcs"] == n and not m["failed_rpcs"]:
            trace = offers.check(m, n, rate)
            out.update(offer_p99=trace["offer_p99"]/1e3, start_p99=trace["start_p99"]/1e3,
                       peak_outstanding=trace["peak_outstanding"])
            count = m["successful_rpcs"]
            if count:
                counts = screen.writes(row["wire"], count)
                out["writes"] = counts["writes"]/count
                out["data"] = counts["data_frames"]/count
    # Never report percentiles or per-success resource ratios from a failed launch.
    if not complete:
        return out
    require(m["first_response_samples"] == n, "first response missing")
    for key in (FIRST, DONE, SERVICE):
        distribution(m, key, n)
    require(all(m[k][q] <= m[DONE][q] for k in (FIRST, SERVICE)
                for q in ("p50_nanos", "p99_nanos", "max_nanos")), "delivery or dispatch after completion")
    p50 = m[DONE]["p50_nanos"]
    for q in ("p50", "p99", "max"):
        lag = m["scheduling_lag_nanos"][q]
        out["lag_" + q] = lag / 1e3
        out["within_" + q] = lag * 10 <= p50
    out["end50"] = p50 / 1e3
    if not writes:
        out.update(qps=m["throughput_qps"], first=m[FIRST]["p99_nanos"]/1e3,
                   final=m[DONE]["p99_nanos"]/1e3, **{k:row[k]/n for k in COSTS})
    return out


def load(path, writes, stock=f.STOCK, probe=f.PROBE):
    cells = defaultdict(lambda: defaultdict(list))
    with gzip.open(path, "rt") as log:
        head = json.loads(next(log))
        start = head.pop("start")
        require(head == dict(pin=f.PIN, workers=2, stock=stock, client_cpus=f.CLIENT_CPUS,
                             server_cpus=f.SERVER_CPUS, mode="writes" if writes else "timing",
                             probe=probe if writes else None), "stock, observer, mode or CPU mismatch")
        for job in f.schedule():
            _, depth, gap, arm = job
            cells[depth, gap][arm].append(check(json.loads(next(log)), job, writes))
        end = json.loads(next(log))["end"]
        require(not log.read() and end["nr_throttled"] >= start["nr_throttled"], "bad footer")
    return cells, end["nr_throttled"] - start["nr_throttled"]


def report(path, writes, **pins):
    cells, throttles = load(path, writes, **pins)
    rows = [r for arms in cells.values() for repeats in arms.values() for r in repeats]
    print("writes" if writes else "timing", "launches", len(rows), "throttles", throttles)
    totals = ("offered", "ok", "rejected", "failed", "missing")
    print(*(f"{k}={sum(r[k] for r in rows)}" for k in totals))
    for gap in (0, 10):
        group = [row for (depth, g), arms in cells.items() if g == gap
                 for launches in arms.values() for row in launches]
        full = [r for r in group if r["complete"]]
        rejected = [r for r in group if r["rejected"]]
        print("gap ms", gap, "fully admitted successes", len(full), "of", len(group),
              "within lag budget p50/p99/max",
              *(sum(r[k] for r in full) for k in ("within_p50", "within_p99", "within_max")))
        print("max lag over eight periods", sum(r["over_window"] for r in full), "of", len(full),
              "complete and", sum(r["over_window"] for r in rejected), "of", len(rejected),
              "with rejections")
    keys = (("writes", "data", "offer_p99", "start_p99", "peak_outstanding")
            if writes else ("qps", "first", "final", *COSTS))
    for shape in f.CASES:
        arms = cells[shape]
        print("slots, gap ms", *shape)
        for arm in f.ARMS:
            group = arms[arm]
            if not all(r["complete"] for r in group):
                print(arm, "incomplete", *(f"{k}={sum(r[k] for r in group)}" for k in totals))
                continue
            print(arm, *(f"{k}={median(r[k] for r in group):.3f}" for k in
                         (*keys, "end50", "lag_p50", "lag_p99", "lag_max")),
                  *(f"{k}={sum(r[k] for r in group)}/6" for k in
                    ("within_p50", "within_p99", "within_max")))
        # A complete block must be on time in every arm. No cherry-picking blocks.
        eligible = not throttles and all(r["complete"] and r["within_max"]
                                        for group in arms.values() for r in group)
        if not writes and eligible:
            for block in zip(*arms.values(), strict=True):
                rates = [r["qps"] for r in block]
                eligible &= max(rates) <= 1.02 * min(rates)
        if not eligible:
            print("HOLD. Unmatched admission, lag, CPU quota or achieved rate.")
        elif not writes:
            for a,b in (("repeat","base"), ("base","tonic"), ("repeat","tonic")):
                for key in keys:
                    ratios = [x[key]/y[key] if key == "qps" else y[key]/x[key]
                              for x,y in zip(arms[a], arms[b], strict=True)]
                    print(a, "vs", b, key, f"{median(ratios):.3f}x")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("capture", type=Path)
    p.add_argument("--writes", action="store_true")
    p.add_argument("--stock", type=Path, help="local rebuild")
    p.add_argument("--probe", type=Path, help="locally rebuilt socket probe")
    a = p.parse_args()
    report(a.capture, a.writes, stock=f.digest(a.stock) if a.stock else f.STOCK,
           probe=f.digest(a.probe) if a.probe else f.PROBE)
