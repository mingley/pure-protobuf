"""RX-10u. Connection work before Tokio dispatches a deferred handler's wake."""
import argparse
from bisect import bisect_right
import gzip
from hashlib import sha256
import json
from pathlib import Path
from statistics import median
import sys

EVIDENCE = Path("docs/evidence")
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(EVIDENCE / "rx-10t/reader"))
import reader
from reader import channel, old, require

STUDIES = {"q": EVIDENCE / "rx-10q", "t": EVIDENCE / "rx-10t/reader"}


def selected(record):
    if record["job"][1:] != [8, "native", "trace"]:
        return
    for values in record.get("tail", ()):
        call = dict(zip(old.COLUMNS, values, strict=True))
        if call["sid"] > 15 and call["exhausted"] is not None:
            yield call


def extend(raw, record):
    polls = raw["polls"]
    begins = [p[14] for p in polls]
    events = []
    for c in selected(record):
        sid = c["sid"]
        start = raw["clients"][sid//2][1]
        end, dispatch = (start+c[k] for k in ("poll_end", "dispatch"))
        owner = bisect_right(begins, end) - 1
        require(owner >= 0 and end <= polls[owner][15], "depleted poll owner")
        # Retain only *whole* intervening polls ending by wake dispatch.
        turns = []
        for i in range(owner, len(polls)):
            p = polls[i]
            if p[15] > dispatch:
                break
            turns.append([p[14]-start, p[15]-start, p[16], p[1]])
        siblings = [[2*i+1, s[0]-start, s[5]-start] for i, s in enumerate(raw["streams"])
                    if end < s[0] and s[5] < dispatch]
        events.append([*record["job"][:2], sid, turns, siblings])
    return events


def check(c, item, n):
    sid, turns, siblings = item
    require(type(sid) is int and c["sid"] == sid, "wrong stream")
    end, dispatch, resumed = (c[k] for k in ("poll_end", "dispatch", "resumed"))
    require(turns and turns[0][0] <= c["gate"] <= end <= turns[0][1]
            and dispatch <= resumed, "owner or wake order")
    owner = turns[0][2]
    same = spare = wall = 0
    first_spare = None
    last = turns[0][0]
    for i, (begin, finish, tid, left) in enumerate(turns):
        # The first poll may start before the client begins this RPC.
        require(all(type(x) is int for x in (begin, finish, tid, left))
                and last <= begin <= finish <= dispatch and tid > 0
                and 0 <= left <= 128, "poll or budget")
        last = finish
        if i and tid == owner:
            same += 1
            wall += finish - begin
            if left:
                spare += 1
                if first_spare is None:
                    first_spare = finish
    last_id, last_time = sid, end
    for other, queued, submitted in siblings:
        require(all(type(x) is int for x in (other, queued, submitted))
                and last_id < other < 2*n and other % 2 == 1 and end < queued
                and last_time <= queued <= submitted < dispatch, "sibling order")
        last_id, last_time = other, queued
    later = None if first_spare is None else sum(q > first_spare for _, q, _ in siblings)
    return dict(first=c["decoded"], service=c["submitted"]-c["first"],
                defer=dispatch-end, ready=resumed-dispatch, wall=wall,
                turns=same, spare=spare, siblings=len(siblings),
                delay=None if first_spare is None else dispatch-first_spare, later=later)


def anchors(path, study):
    records = channel.load(path)
    study.validate(records)
    cfg = records[0]
    require(cfg["count"] == 2048 and cfg["blocks"] == 6 and not cfg["trace_only"]
            and cfg["cpus"] == [0, 1, 2, 3] and records[-1]["throttles"] == 0, "launch configuration or throttle")
    return records


def export(study, source, anchor, dest):
    records = anchors(anchor, study)
    events = []
    with gzip.open(source, "rt") as f:
        cfg = old.line(f)
        require(all(cfg[k] == v for k, v in records[0].items() if not k.endswith("_ns")),
                "different capture configuration")
        for record in records[1:-1]:
            row = old.line(f)
            # Revalidate every raw call and match the complete public export.
            require(study.compact(row, record["job"], cfg["count"]) == record,
                    "launch differs from compact capture")
            if list(selected(record)):
                events += extend(row["raw"], record)
            del row
        require(old.line(f)["end"]["nr_throttled"] == cfg["begin"]["nr_throttled"]
                and not f.read(), "raw footer")
    data = dict(anchor=sha256(anchor.read_bytes()).hexdigest(), events=events)
    summarize(records, replay(records, data, anchor))
    with dest.open("xb") as f:
        f.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))


def replay(records, data, anchor):
    require(data["anchor"] == sha256(anchor.read_bytes()).hexdigest(), "anchor mismatch")
    samples = []
    expected = ((record["job"][:2], c) for record in records[1:-1] for c in selected(record))
    for (job, c), event in zip(expected, data["events"], strict=True):
        block, depth, *item = event
        require(type(block) is int and type(depth) is int and [block, depth] == job, "wrong launch")
        samples.append(check(c, item, records[0]["count"]))
    return samples


def report():
    fingerprint = None
    for prefix, directory in STUDIES.items():
        previous = None
        for name in ("results", "repeat"):
            path = directory / (name + ".gz")
            records = anchors(path, reader if prefix == "t" else channel)
            cfg = records[0]
            if fingerprint is None:
                fingerprint = cfg["hashes"]
            require(fingerprint == cfg["hashes"] and previous != records, "binary or repeated capture")
            previous = records
            with gzip.open(HERE / f"{prefix}-{name}.gz", "rt") as f:
                samples = replay(records, json.load(f), path)
            print(prefix, name)
            summarize(records, samples)


def summarize(records, samples):
    for depth in (1, 8):
        launches = [r for r in records[1:-1] if r["job"][1:] == [depth, "native", "trace"]]
        if launches:
            print(depth, "slots, deferred/total", sum(r["deferred"] for r in launches),
                  sum(r["joined"] for r in launches))
    if not samples:
        print("no deferred later calls in the eight-slot tail")
        return
    print("tail", len(samples), "over half of first reply",
          *(f"{k}={sum(2*s[k]>s['first'] for s in samples)}"
            for k in ("service", "defer", "wall", "ready")))
    print("median us", *(f"{k}={median(s[k] for s in samples)/1000:.2f}"
                          for k in ("first", "service", "defer", "wall", "ready")))
    for k in ("turns", "spare", "siblings"):
        counts = [s[k] for s in samples]
        print(k, "any", sum(map(bool, counts)), "min/median/max", min(counts),
              median(counts), max(counts))
    spare = [s for s in samples if s["spare"]]
    if spare:
        print("after first spare turn, median dispatch delay us",
              round(median(s["delay"] for s in spare)/1000, 2),
              "over half", sum(2*s["delay"] > s["first"] for s in spare),
              "any fresh siblings", sum(bool(s["later"]) for s in spare),
              "median count", median(s["later"] for s in spare))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--export", nargs=4, metavar=("q|t", "RAW", "COMPACT", "OUTPUT"))
    args = parser.parse_args()
    if args.export:
        key, *paths = args.export
        export({"q": channel, "t": reader}[key], *map(Path, paths))
    else:
        report()
