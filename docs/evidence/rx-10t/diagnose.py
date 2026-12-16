"""Replay the complete admission trace alongside the unchanged RX-10s timing control."""
import argparse
from collections import Counter, defaultdict
import gzip
import json
from pathlib import Path
from statistics import median
import sys

CONTROL = Path("docs/evidence/rx-10s")
ORIGINAL = "3bdf56f708fd7e646fe7ae93126f7a59063562b925ef2a3c511d77b1f25658ed"
sys.path.insert(0, str(CONTROL))
import fixed
from fixed import require
import offers
import replay
sys.path.pop(0)


def timeline(m, count, rate):
    """Reconstruct clocks and lower bounds on pending and active tasks at rejection."""
    offers.check(m, count, rate)
    events = m["offer_trace"]["offers"]
    records, prior = [], []
    for i, e in enumerate(events):
        due, now = e["scheduled_ns"], e["offered_ns"]
        if i:
            # This loop is the only acquirer. Completions can only add free permits.
            prev = events[i-1]
            require(e["permits_before"] >= prev["permits_before"] - int(prev["admitted"]),
                    "missing admission or impossible permit loss")
        # The timestamp precedes the free-permit snapshot. A finish does
        # not imply the task has dropped its permit by this point.
        prior = [(s, end) for s, end in prior if end > now]
        row = dict(index=i, due_to_offer=now-due, admitted=e["admitted"],
                   free=e["permits_before"], pending=sum(s > now for s,_ in prior),
                   active=sum(s <= now for s,_ in prior))
        if e["admitted"]:
            start, finish = e["task_start_ns"], e["task_finish_ns"]
            row.update(offer_to_start=start-now, active_ns=finish-start, end_to_end=finish-due)
            prior.append((start, finish))
        else:
            # Reject before recording lag, then continue to the next offer.
            # The maximum lag over all calls also bounds the rejection time.
            following = events[i+1]["offered_ns"] if i+1 < count else m["duration_nanos"]
            upper = min(following, due + m["scheduling_lag_nanos"]["max"])
            require(upper >= now, "rejection outside its observed time bounds")
            pending = sum(s > upper for s,_ in prior)
            active = sum(s < now and end > upper for s,end in prior)
            require(pending + active <= 8, "excess occupied slots")
            row.update(window_ns=upper-now, pending_min=pending, active_min=active,
                       unknown=8-pending-active)
        records.append(row)
    return records


def check(row, job):
    n, rate, _, (server, client) = fixed.commands(job, False)
    require(row["commands"] == [server, [*client, f"--trace-offers={n}"]]
            and "wire" not in row, "unexpected command or socket observer")
    m = row["metrics"]
    phase = timeline(m, n, rate)
    for point in phase:
        if not point["admitted"]:
            point["job"] = job
    # The remaining fields follow RX-10s unchanged, including the rejection
    # exit status, full body checks and all scheduled arrivals in the counts.
    plain = {k:v for k,v in m.items() if k != "offer_trace"}
    base = dict(row, commands=[server, client], metrics=plain)
    stats = replay.check(base, job, False)
    if not stats["complete"]:
        # Validate the admitted population but keep it out of performance comparisons.
        for key in (replay.FIRST, replay.SERVICE, replay.DONE):
            replay.distribution(m, key, stats["ok"])
    return stats, phase


def load(path, stock):
    cells, points = defaultdict(lambda: defaultdict(list)), defaultdict(list)
    with gzip.open(path, "rt") as log:
        head = json.loads(next(log))
        start = head.pop("start")
        require(head == dict(pin=fixed.PIN, stock=stock, workers=2,
                             client_cpus=fixed.CLIENT_CPUS, server_cpus=fixed.SERVER_CPUS,
                             mode="offers", probe=None), "build, observer or CPU mismatch")
        for job in fixed.schedule():
            _, depth, gap, arm = job
            stats, records = check(json.loads(next(log)), job)
            cells[depth,gap][arm].append(stats)
            points[depth,gap].extend(records)
        end = json.loads(next(log))["end"]
        require(not log.read() and end["nr_throttled"] >= start["nr_throttled"], "bad footer")
    return cells, points, end["nr_throttled"] - start["nr_throttled"]


def eligible(arms, throttles):
    if throttles or not all(r["complete"] and r["within_max"] for a in arms.values() for r in a):
        return False
    for group in zip(*(arms[a] for a in fixed.ARMS), strict=True):
        rates = [r["qps"] for r in group]
        if max(rates) > 1.02 * min(rates):
            return False
    return True


def controls(name, arms, throttles):
    group = [r for a in fixed.ARMS for r in arms[a]]
    full = [r for r in group if r["complete"]]
    print(name, "offered", sum(r["offered"] for r in group),
          "ok", sum(r["ok"] for r in group), "rejected by base/repeat/tonic",
          *(sum(r["rejected"] for r in arms[a]) for a in fixed.ARMS),
          "complete/18", len(full), "within lag p50/p99/max",
          *(sum(r["within_"+q] for r in full) for q in ("p50","p99","max")),
          "eligible", eligible(arms, throttles))
    # Never report latency or per-success CPU for incomplete groups.
    for arm in fixed.ARMS:
        launches = arms[arm]
        if all(r["complete"] for r in launches):
            print(" ", name, arm, *(f"{k}={median(r[k] for r in launches):.3f}"
                  for k in ("qps", "first", "final", *replay.COSTS)))


def phases(events):
    rejected = [e for e in events if not e["admitted"]]
    p99 = lambda field: offers.pick([e[field] for e in events if field in e], 99)/1e3
    # Scheduled-to-check is measured over every offer. Later stages only exist
    # after admission. These pooled event clocks are diagnostic, not ratios.
    print("per-offer p99 us", *(f"{k}={p99(k):.3f}" for k in
          ("due_to_offer", "offer_to_start", "active_ns")))
    print("rejections", len(rejected), "with pending/active at precheck",
          *(sum(e[k] > 0 for e in rejected) for k in ("pending", "active")),
          "with pending/active throughout", *(sum(e[k] > 0 for e in rejected)
          for k in ("pending_min", "active_min")))
    print("slots across rejections", *(f"{k}={sum(e[k] for e in rejected)}"
          for k in ("pending_min", "active_min", "unknown")))
    if rejected:
        histogram = Counter((e["pending_min"], e["active_min"]) for e in rejected)
        print("minimum (pending,active) -> rejections", dict(sorted(histogram.items())))


def report(path, stock, baseline):
    if baseline == CONTROL/"timing.gz":
        require(fixed.digest(baseline) == ORIGINAL, "saved timing control changed")
    traced, events, throttles = load(path, stock)
    control, control_throttles = replay.load(baseline, False, stock=stock)
    print("throttles timing/traced", control_throttles, throttles)
    for shape in fixed.CASES:
        print("slots, gap ms", *shape)
        controls("timing", control[shape], control_throttles)
        controls("traced", traced[shape], throttles)
        phases(events[shape])
        if not eligible(control[shape], control_throttles) or not eligible(traced[shape], throttles):
            print("HOLD. Admission, lag, CPU quota or achieved-rate gate missed.")
    print("all burst diagnostics")
    phases(events[1,0] + events[8,0])
    print("rejections by [block, slots, gap, arm] and zero-based offer index")
    for key in fixed.CASES:
        for r in events[key]:
            if not r["admitted"]:
                print(r["job"], r["index"], "pending/active at precheck",
                      r["pending"], r["active"], "throughout at least",
                      r["pending_min"], r["active_min"], "unknown", r["unknown"])


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("trace", type=Path)
    p.add_argument("--stock", type=Path, help="local stock build for both captures")
    p.add_argument("--timing", type=Path, default=CONTROL/"timing.gz")
    a = p.parse_args()
    report(a.trace, fixed.digest(a.stock) if a.stock else fixed.STOCK, a.timing)
