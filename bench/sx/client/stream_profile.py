"""Replay the single-stream client control, kept separate from the SX scores."""

import argparse
from collections import Counter
import gzip
import json
from pathlib import Path

from report import validate


def samples(root, name):
    profiled = name == "profile"
    rows = (root / f"{name}.jsonl").read_text().splitlines()
    if len(rows) != (6 if profiled else 12):
        raise ValueError(f"incomplete {name} pass")
    result = {}
    for index, line in enumerate(rows):
        row = json.loads(line)
        if not isinstance(row, dict) or not str(row.get("start", "")).isdecimal():
            raise ValueError("invalid sample or missing start tag")
        rep = index // 2 + 1
        order = ("pbrs", "tonic") if (rep % 2) != profiled else ("tonic", "pbrs")
        client = order[index % 2]
        if name == "scheduler":
            counters = row.pop("client_thread", None)
            if not isinstance(counters, dict):
                raise ValueError("need a scheduler-stats build")
            for key in ("runtime_ns", "wait_ns", "voluntary", "involuntary", "slices"):
                if type(counters.get(key)) is not int or counters[key] < 0:
                    raise ValueError(f"bad scheduler counter {key}")
            if not counters["runtime_ns"] or not counters["slices"]:
                raise ValueError("inactive scheduler counters")
        validate(row, (("h2c", "pingpong", "stream"), client, "time", str(rep)), "tonic")
        if name == "scheduler":
            row["client_thread"] = counters
        result[rep, client] = row
    return result


def callgrind(text, row):
    # The launcher requests uncompressed names and positions, one Ir event.
    # Each calls= line owns the following inclusive cost. All other cost
    # lines are self instructions. Summing both would count work repeatedly.
    lines = text.splitlines()
    if not {"part: 2", "events: Ir", "positions: line"}.issubset(lines):
        raise ValueError("expected the second instruction dump")
    cmd = next((line for line in lines if line.startswith("cmd:")), "").split()
    for field in ("client", "rep", "start"):
        if f"{field}={row[field]}" not in cmd:
            raise ValueError(f"profile does not match {field}")
    marks = [s.split("=", 1)[1] for s in lines if s.startswith("desc: Trigger: --dump-before=")]
    if len(marks) != 1 or not marks[0].endswith("8Snapshot4take"):
        raise ValueError("missing measurement boundary")

    count = Counter()
    cost = Counter()
    total = 0
    source = target = None
    pending = None
    for line in lines:
        if line.startswith("fn="):
            source = line[3:]
        elif line.startswith("cfn="):
            target = line[4:]
        elif line.startswith("calls="):
            if pending is not None or not target or not source:
                raise ValueError("invalid call graph edge")
            pending = int(line.split()[0][6:])
        elif line and line[0].isdigit():
            _, instructions = map(int, line.split())
            if pending is None:
                total += instructions
                continue
            if target == marks[0]:
                count["snapshots"] += pending
            if target.endswith("4Slot6record"):
                count["replies"] += pending
            if "5tokio7runtime4task5waker11wake_by_val" in target:
                count["wake"] += pending
            if target == "epoll_wait":
                count["epoll"] += pending
            if "5tokio7runtime4task3raw4poll" in target:
                if "11client_pbrs4main" not in source:
                    raise ValueError("check for nested polls before adding inclusive costs")
                if "6Client5drive" in target:
                    site = "driver"
                elif "13run_bidi_live" in target:
                    site = "upload"
                elif "23finish_h2_with_executor" in target:
                    site = "connection"
                elif "3Pin" in target and "3Box" in target:
                    site = "boxed"
                else:
                    raise ValueError("unrecognized task poll")
                count[site] += pending
                cost[site] += instructions
            pending = target = None

    if pending is not None or total <= 0 or {f"summary: {total}", f"totals: {total}"} - set(lines):
        raise ValueError("unreconciled instruction count")
    if count["snapshots"] != 1 or count["replies"] != row["calls"]:
        raise ValueError("profile and measured replies differ")
    sites = {"driver", "upload", "connection"} if row["client"] == "pbrs" else {"driver", "boxed"}
    if set(cost) != sites or not count["wake"] or not count["epoll"] or sum(cost.values()) >= total:
        raise ValueError("incomplete task attribution")
    count["poll"] = sum(count[site] for site in sites)
    cost["outside"] = total - sum(cost.values())
    return count, cost


def results(root, *, include_scheduler=True):
    timed = samples(root, "time")
    traced = samples(root, "profile")
    scheduled = samples(root, "scheduler") if include_scheduler else None
    # The upstream launcher tags both passes as time. A Callgrind row
    # spliced into a matching time slot would otherwise satisfy its schema.
    for key, row in traced.items():
        if row["start"] == timed[key]["start"]:
            raise ValueError("profile reused as timing sample")
    profiles = {}
    for (rep, client), row in traced.items():
        path = root / f"{client}-{rep}.cg.gz"
        with gzip.open(path, "rt") as f:
            profiles[rep, client] = callgrind(f.read(), row)
    return timed, profiles, scheduled


def show(timed, profiles, scheduled):
    print("| Run | First | Exchanges/s | Ratio | p50 µs | p99 µs | Client CPU µs | Server CPU µs |")
    print("|---:|---|---:|---:|---:|---:|---:|---:|")
    for rep in range(1, 7):
        a, b = timed[rep, "pbrs"], timed[rep, "tonic"]
        first = "pbrs" if rep % 2 else "Tonic"
        fields = [str(rep), first, f"{a['calls_per_s']:,.0f} / {b['calls_per_s']:,.0f}",
                  f"{a['calls_per_s'] / b['calls_per_s']:.3f}×"]
        for name in ("p50_us", "p99_us", "client_cpu_us_per_call", "server_cpu_us_per_call"):
            fields.append(f"{a[name]:.2f} / {b[name]:.2f}")
        print("| " + " | ".join(fields) + " |")

    print()
    print("| Run | Client | Replies | Instructions | Driver | Upload | Connection | Boxed tasks | Outside | Task polls | wake_by_val | epoll_wait |")
    print("|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
    for (rep, client), (counts, cost) in sorted(profiles.items()):
        n = counts["replies"]
        fields = [str(rep), client, f"{n:,}", f"{sum(cost.values()) / n:,.0f}"]
        for site in ("driver", "upload", "connection", "boxed", "outside"):
            fields.append(f"{cost[site] / n:,.0f}" if site in cost else "—")
        fields.extend(f"{counts[k] / n:.3f}" for k in ("poll", "wake", "epoll"))
        print("| " + " | ".join(fields) + " |")

    if scheduled is None:
        return
    print()
    print("| Run | CPU µs | Runnable wait µs | Voluntary switches | Involuntary per 1,000 |")
    print("|---:|---:|---:|---:|---:|")
    for rep in range(1, 7):
        fields = [str(rep)]
        for name, scale in (("runtime_ns", 0.001), ("wait_ns", 0.001), ("voluntary", 1), ("involuntary", 1000)):
            pair = []
            for client in ("pbrs", "tonic"):
                row = scheduled[rep, client]
                pair.append(f"{row['client_thread'][name] * scale / row['calls']:.3f}")
            fields.append(" / ".join(pair))
        print("| " + " | ".join(fields) + " |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--without-scheduler", action="store_true", help="replay only timing and Callgrind")
    args = parser.parse_args()
    try:
        show(*results(args.root, include_scheduler=not args.without_scheduler))
    except (ValueError, OSError, OverflowError, KeyError) as error:
        parser.error(str(error))
