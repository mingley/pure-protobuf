"""Validate RX-10l and separate a child's own wake from unrelated connection polls."""
from bisect import bisect_right
from collections import Counter, defaultdict
import gzip
import json
import lzma
from math import ceil
from pathlib import Path
from re import fullmatch
from runpy import run_path
from statistics import median
import sys

from capture import CASES, COMMANDS, COUNT, compare, jobs, require, totals


def budget(raw):
    polls = raw["polls"]
    counts = totals(dict(wakes=raw["wakes"], polls=[p[:14] for p in polls]))
    require(not counts["other"], "unattributed charge")
    last = 0
    for p in polls:
        begin, end, tid = p[14:]
        require(all(type(v) is int for v in p[14:]) and 0 < begin <= end
                and last <= begin and tid > 0, "outer poll order")
        last = end
    owners = (p for p in polls for _ in range(p[3]))
    last = 0
    for t, p in zip(raw["grants"], owners, strict=True):
        require(type(t) is int and last <= t and p[14] <= t <= p[15], "write grant")
        last = t
    return counts


def intervals(s, middle, counts):
    (exhausted, register, added, merged, dispatch, returned, registered, child,
     insert, inserted, duplicate, notified, parent, popped, end, resumed, state) = s[18:]
    require(s[7] >= 2 and s[14] <= s[15] <= exhausted <= register
            and bool(added) != bool(merged) and register <= (added or merged) <= registered
            <= end <= resumed <= s[10], "deferred registration")
    require(registered <= dispatch <= child <= returned and bool(insert) != bool(duplicate),
            "child wake")
    counts["merged"] += bool(merged)
    counts["intervening"] += bool(middle)
    counts["spare"] += any(p[1] for p in middle)
    counts["spare_before_dispatch"] += any(p[1] and p[15] <= dispatch for p in middle)
    if duplicate:
        require(child <= duplicate <= returned
                and not any((inserted, notified, parent, popped, state)), "duplicate attribution")
        counts["duplicate"] += 1
        return None
    require(child <= insert <= inserted <= notified <= returned, "enqueue order")
    require((not parent and state == 0) or
            (inserted <= parent <= notified and state in (1, 2)), "parent callback")
    counts[("no_callback", "idle_callback", "polling_callback")[state]] += 1
    # A dequeuer can run before enqueue or the notification returns.
    require(insert <= popped <= resumed, "dequeue order")
    counts["after_insertion"] += any(p[14] >= inserted for p in middle)
    counts["dequeued_before_return"] += popped < returned
    counts["repoll_before_return"] += resumed < returned
    if dispatch < end:
        counts["overlap"] += 1
        return None
    counts["dispatch_majority"] += 2 * (dispatch - end) >= resumed - end
    return dict(wait=resumed - end, defer=dispatch - end, issue=insert - dispatch,
                queue=popped - insert, resume=resumed - popped, validate=s[10] - resumed)


def analyze(raw):
    counts = budget(raw)
    polls = raw["polls"]
    begins = [p[14] for p in polls]
    def owner(t):
        i = bisect_right(begins, t) - 1
        require(i >= 0 and t <= polls[i][15], "outside connection poll")
        return i

    gates, empty = Counter(), Counter()
    samples = []
    require(len(raw["streams"]) == COUNT, "stream count")
    previous_queue = previous_pop = 0
    for s in raw["streams"]:
        require(len(s) == 35 and all(type(v) is int and v >= 0 for v in s), "stream fields")
        (queued, data, popped, dispatch, first, submitted, encoded, n, active, cpu,
         handler, spawn, spawned, producer, gate, depleted, accept, returned) = s[:18]
        require(previous_queue <= queued and previous_pop <= popped, "accept order")
        previous_queue, previous_pop = queued, popped
        require(0 < queued <= popped <= dispatch <= first <= gate <= handler <= spawn
                <= spawned <= submitted <= encoded and queued <= data <= gate and spawn <= producer
                and 0 < accept <= returned <= popped and queued <= returned and n > 0
                and active <= submitted - first and owner(accept) == owner(dispatch), "RPC order")
        i = owner(gate)
        gates[i] += 1
        if not depleted:
            require(not any(s[18:]), "unexpected deferred tag")
            continue
        empty[i] += 1
        j = owner(s[33])
        require(i == owner(s[32]) and i <= j == owner(handler), "resuming connection poll")
        row = intervals(s, polls[i+1:j], counts)
        if row:
            samples.append(row)
    for i, p in enumerate(polls):
        require((gates[i], empty[i]) == (p[11], p[12]), "per-poll handlers")
    return counts, samples


def validate(data):
    require(data["commands"] == COMMANDS and data["workers"] == 2
            and len(data["hashes"]) == len(set(data["hashes"])) == 2
            and all(fullmatch("[0-9a-f]{64}", h) for h in data["hashes"]), "capture configuration")
    counts, samples, metrics = defaultdict(Counter), defaultdict(list), {}
    for row, job in zip(data["rows"], jobs(), strict=True):
        compare.check(row, job)
        metrics[tuple(job)] = row["metrics"]
        require(("raw" in row) == (job[2] == "ab-trial"), "wrong trace arm")
        if "raw" in row:
            c, s = analyze(row["raw"])
            counts[job[1]].update(c)
            samples[job[1]].extend(s)
    return counts, samples, metrics


def report(folder):
    with lzma.open(folder / "wakes.json.xz", "rt") as f:
        data = json.load(f)
    counts, samples, metrics = validate(data)
    control = folder / "aa.json.gz"
    with gzip.open(control, "rt") as f:
        aa = json.load(f)
    require(aa["sha256"] == data["hashes"][0] and aa["cpus"] == data["cpus"], "stock mismatch")
    run_path("docs/evidence/rx-10k/control.py")["report"](control)
    print("Short runs", data["cpus"], data["end"]["nr_throttled"] - data["start"]["nr_throttled"],
          "throttles. Per-arm medians in label order", compare.ARMS)
    for case in CASES:
        for key in (compare.FIRST, compare.TOTAL, "throughput_qps"):
            def value(block, arm):
                v = metrics[block, case, arm][key]
                return v if key == "throughput_qps" else v["p99_nanos"] / 1000
            print(case, key, *(round(median(value(i, arm) for i in range(len(compare.orders))), 2)
                               for arm in compare.ARMS))
        print(case, json.dumps(dict(sorted(counts[case].items()))))
        rows = samples[case]
        if rows:
            print(case, len(rows), "unique insertions, non-overlapping. Median and p99 µs")
            for key in rows[0]:
                values = sorted(r[key] for r in rows)
                print(key, round(median(values)/1000, 3), round(values[ceil(.99*len(rows))-1]/1000, 3))


if __name__ == "__main__":
    report(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).parent)
