"""RX-10q. Follow the first streaming response through the channel and H2."""
import argparse
from bisect import bisect_right
from collections import defaultdict
import gzip
import json
from pathlib import Path
from statistics import median
import struct
import sys
from unittest.mock import patch

sys.path.insert(0, "docs/evidence/rx-10o")
import pair
import run
import summarize as old
from pair import require

MARKS = struct.Struct("<39Q")
EVENTS = ["send_start", "send_complete", "receive", "data_submit"]


def read(trace, budget, stages, client, count):
    """The snapshot is indexed by stream ID on this single connection."""
    require(len(stages) == count * MARKS.size, "channel record width or count")
    with patch.object(pair.wire, "MARKS", MARKS):
        raw = pair.read(trace, budget, stages, client, count)
    raw["channel"] = [[2*i+1, *s[35:]] for i, s in enumerate(raw["streams"])]
    raw["streams"] = [s[:35] for s in raw["streams"]]
    return raw


def check(sid, stamps, producer, submitted, data_start, done):
    # Publication can wake another worker before send().await returns.
    # The producer must, however, send three more replies before completion.
    key, start, returned, recv, submit = stamps
    require(all(map(old.natural, stamps)) and sid == key, "channel ID or timestamp")
    require(producer <= start <= recv <= submit <= data_start and submitted <= submit
            and start <= returned <= done, "channel order")


def join(raw, peer, n):
    """Check *all* stream IDs, including calls outside the selected tail."""
    calls = pair.join(raw, peer, n)
    require(len(raw.get("channel", [])) == n, "channel count")
    for c, s, stamps in zip(calls, raw["streams"], raw["channel"], strict=True):
        check(c["sid"], stamps, s[13], c["submitted"], c["data_start"], c["done"])
    return calls


def between_polls(polls, begins, recv, submit, start):
    """Intervals outside the native connection poll, not time off CPU."""
    def owner(t):
        i = bisect_right(begins, t) - 1
        require(i >= 0 and t <= polls[i][15], "outside native connection poll")
        return i
    return [[polls[i][15]-start, begins[i+1]-start]
            for i in range(owner(recv), owner(submit))]


def compact(row, job, n):
    with patch.object(run, "join", join):
        record = old.compact(row, job, n)
    if record["joined"]:
        raw = row["raw"]
        record["channel"] = []
        first_data = {}
        for sid, length, kind, _ in raw["frames"]:
            if kind == 0 and length > 0:
                first_data.setdefault(sid, length)
        begins = [p[14] for p in raw["polls"]]
        for tail in record["tail"]:
            sid = tail[0]
            start = raw["clients"][sid // 2][1]
            key, *events = raw["channel"][sid // 2]
            spans = (between_polls(raw["polls"], begins, events[2], events[3], start)
                     if job[2] == "native" else None)
            record["channel"].append([key, [v-start for v in events], first_data[sid], spans])
    return record


def validate(records):
    old.validate(records)  # Job rotation, metrics, call order, tail rank, clocks.
    h = records[0]
    require(h["events_ns"] == EVENTS and all(map(old.natural, h["cpus"]))
            and len(set(h["cpus"])) == len(h["cpus"]) > 0, "probe configuration")
    groups = defaultdict(list)
    for r in records[1:-1]:
        block, depth, peer, mode = r["job"]
        require(("channel" in r) == (mode == "trace"), "unexpected or missing channel trace")
        if mode != "trace":
            continue
        for values, (sid, times, size, spans) in zip(r["tail"], r["channel"], strict=True):
            c = dict(zip(old.COLUMNS, values, strict=True))
            check(c["sid"], [sid, *times], c["producer"], c["submitted"], c["data_start"], c["done"])
            c.update(zip(EVENTS, times, strict=True), block=block, first_data=size, spans=spans)
            require(old.natural(size) and 0 < size <= 4*pair.MESSAGE, "first DATA bytes")
            require((peer == "native" and isinstance(spans, list))
                    or (peer == "tonic" and spans is None), "native poll attribution")
            if spans is not None:
                last = c["receive"]
                for end, begin in spans:
                    require(old.natural(end) and old.natural(begin)
                            and last <= end <= begin <= c["data_submit"], "poll boundaries")
                    last = begin
            groups[depth, peer, c["exhausted"] is not None, c["sid"] <= 15].append(c)
    return groups


def export(path, dest):
    with gzip.open(path, "rt") as f:
        cfg = old.line(f)
        rows = [dict(old.header(cfg), cpus=cfg["cpus"], offsets_ns=old.COLUMNS,
                     latency_ns=old.METRICS, events_ns=EVENTS)]
        for job in run.schedule(cfg["blocks"], cfg["trace_only"]):
            rows.append(compact(old.line(f), job, cfg["count"]))
        rows.append(dict(throttles=old.line(f)["end"]["nr_throttled"]-cfg["begin"]["nr_throttled"]))
        require(not f.read(), "extra raw rows")
    validate(rows)
    data = "".join(json.dumps(r, separators=(",", ":"), allow_nan=False)+"\n" for r in rows)
    with dest.open("xb") as f:
        f.write(gzip.compress(data.encode(), mtime=0))


def intervals(c):
    """Partition RX-10p's gap, clipping stages that overlap the HEADERS write."""
    origin = max(c["producer"], c["header_start"])
    begin = max(origin, c["send_start"])
    recv = max(origin, c["receive"])
    submit = max(origin, c["data_submit"])
    # send_complete is an upper bound on publication, not an ordered phase.
    after_return = max(0, recv-max(begin, c["send_complete"]))
    return dict(gap=c["data_start"]-origin, prepare=begin-origin, channel=recv-begin,
                to_submit=submit-recv, to_write=c["data_start"]-submit,
                after_return=after_return, write_bound=c["data_end"]-origin)


def outside(c):
    origin = max(c["producer"], c["header_start"])
    return sum(max(0, begin-max(end, origin)) for end, begin in c["spans"])


def load(path):
    with gzip.open(path, "rt") as f:
        return list(map(json.loads, f))


def report(path):
    groups = validate(load(path))
    old.report(path)  # Includes paired controls and per-arm first/final p99.
    print("First-reply tail after both producer and HEADERS write start, µs")
    for key, calls in sorted(groups.items()):
        rows = [intervals(c) for c in calls]
        print(*key[:2], "deferred" if key[2] else "-", "first8" if key[3] else "later",
              len(calls), "calls", "receive before send return",
              sum(c["receive"] < c["send_complete"] for c in calls))
        print("  first DATA contains >=2 complete messages",
              sum(c["first_data"] >= 2*pair.MESSAGE for c in calls))
        if key[1] == "native":
            print("  receive to DATA submission spans multiple connection polls",
                  sum(bool(c["spans"]) for c in calls),
                  "median µs between polls", round(median(map(outside, calls))/1000, 2))
        print("  medians", *(f"{k}={median(r[k] for r in rows)/1000:.2f}" for k in rows[0]))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("path", nargs="?", type=Path, help="build directory or raw file for --compact")
    mode = p.add_mutually_exclusive_group(required=True)
    mode.add_argument("--result", type=Path, help="write raw capture")
    mode.add_argument("--compact", type=Path, help="write compact archive")
    mode.add_argument("--report", type=Path, help="read compact archive")
    p.add_argument("--count", type=int, choices=range(1, 16385), metavar="N", default=2048)
    p.add_argument("--blocks", type=int, choices=range(1, 13), default=6)
    p.add_argument("--trace-only", action="store_true")
    a = p.parse_args()
    if a.result and a.path:
        with patch.object(run, "read", read), patch.object(run, "join", join):
            run.capture(a.path.resolve(), a.result, a.count, a.blocks, a.trace_only)
    elif a.compact and a.path:
        export(a.path, a.compact)
    elif a.report and not a.path:
        report(a.report)
    else:
        p.error("use BUILD --result RAW.gz, RAW.gz --compact SMALL.gz or --report SMALL.gz")
