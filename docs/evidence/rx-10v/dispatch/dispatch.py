"""Recheck service-poll thread CPU and socket bounds for the two RX-10u cohorts."""
import gzip
from hashlib import sha256
import json
from pathlib import Path
from statistics import median
import sys

sys.path.insert(0, "docs/evidence/rx-10u/deferred")
import deferred as prior
from deferred import old, reader, require

HERE = Path(__file__).resolve().parent


def anchors(name):
    path = prior.STUDIES["t"] / f"{name}.gz"
    records = prior.anchors(path, reader)
    extra = prior.HERE / f"t-{name}.gz"
    with gzip.open(extra, "rt") as f:
        data = json.load(f)
    prior.replay(records, data, path)
    events = {(b, sid): [turns, siblings] for b, _, sid, turns, siblings in data["events"]}
    return records, events, sha256(extra.read_bytes()).hexdigest()


def cohort(r):
    for tail, reads, channel in zip(r["tail"], r["reads"], r["channel"], strict=True):
        c = dict(zip(old.COLUMNS, tail, strict=True))
        c.update(zip(reader.READS, reads, strict=True), data_submit=channel[1][-1])
        if c["sid"] > 15 and (c["exhausted"] is not None or 2*c["frame_read"] < c["decoded"]):
            yield c


def on_worker(turns, begin, end):
    # Drop the poll that exhausted budget. Use only complete later turns.
    return any(tid == turns[0][2] and lo <= begin <= end <= hi for lo, hi, tid, _ in turns[1:])


def project(raw, r, events):
    block = r["job"][0]
    clients = raw["clients"]
    bounds = reader.pair.boundaries(raw, len(clients))
    # Same selection rule and tie break as the first-reply tail, now on completion.
    final = sorted(([sid, end-start] for sid, start, _, end in clients),
                   key=lambda p: (-p[1], p[0]))[:len(r["tail"])]
    require(prior.extend(raw, r) == [[block, 8, c["sid"], *events[block, c["sid"]]]
                                     for c in prior.selected(r)], "different deferred observations")
    rows = []
    for c in cohort(r):
        sid = c["sid"]
        start = clients[sid//2][1]
        trailer = raw["calls"][bounds[sid][-1]]
        witnesses = []
        if c["exhausted"] is not None:
            turns, siblings = events[block, sid]
            for other, _, submitted in siblings:
                s = raw["streams"][other//2]
                first = s[4]-start
                if s[7] == 1 and on_worker(turns, first, submitted):
                    require(s[8] == submitted-first, "single service poll")
                    _, begin, _, done = clients[other//2]
                    witnesses.append([other, first, s[9], begin-start, done-start])
        rows.append([sid, raw["streams"][sid//2][9], trailer[0]-start, trailer[1]-start, witnesses])
    return [block, final, rows]


def export(source, records, events, anchor):
    launches = []
    with gzip.open(source, "rt") as f:
        cfg = old.line(f)
        require(all(cfg[k] == v for k, v in records[0].items() if not k.endswith("_ns")), "capture header")
        for r in records[1:-1]:
            row = old.line(f)
            require(reader.compact(row, r["job"], cfg["count"]) == r, "RX-10t launch mismatch")
            if r["job"][2:] == ["native", "trace"]:
                launches.append(project(row["raw"], r, events))
            del row
        require(old.line(f)["end"]["nr_throttled"] == cfg["begin"]["nr_throttled"]
                and not f.read(), "raw footer")
    return dict(anchor=anchor, launches=launches)


def work(c, events, witnesses):
    turns, siblings = events
    service = {sid: (queued, submitted) for sid, queued, submitted in siblings}
    cpu = completed = 0
    intervals = []
    for sid, first, ns, start, done in witnesses:
        require(all(type(x) is int for x in (sid, first, ns, start, done)) and sid in service,
                "wrong sibling or noninteger time")
        queued, submitted = service.pop(sid)
        require(start <= queued <= first < submitted <= done and 0 < ns <= submitted-first
                and on_worker(turns, first, submitted), "service order or worker")
        intervals.append((first, submitted))
        cpu += ns
        completed += c["poll_end"] < start and done < c["dispatch"]
    last = c["poll_end"]
    for begin, end in sorted(intervals):
        require(last <= begin < end <= c["dispatch"], "overlapping service intervals")
        last = end
    return cpu, completed


def measure(c, item, event, final):
    sid, cpu, trailer, returned, siblings = item
    first, done = c["decoded"], c["done"]
    require(all(map(old.natural, item[:4])) and sid == c["sid"] and 0 < cpu <= c["active_ns"]
            and c["frame_start"] <= trailer <= c["trailers_read"] <= done
            and (trailer == c["frame_start"] or c["frame_end"] <= trailer)
            and max(trailer, c["frame_end"]) <= returned, "stream, CPU or trailer order")
    # The client may already have read a trailer by the sender's return stamp.
    cutoff = max((-v, k) for k, v in final.items())
    require(final[sid] == done if sid in final else (-done, sid) > cutoff, "completion tail")
    row = dict(cpu=cpu, final_tail=sid in final, write_lo=c["data_start"]-c["data_submit"],
               write_hi=c["data_end"]-c["data_submit"], trailer_gap=max(0, first-c["trailers_read"]),
               three_writes=len({c["header_start"], c["data_start"], trailer}) == 3)
    if event is None:
        require(c["exhausted"] is None and not siblings, "unexpected witnesses")
        row.update(first_half=2*c["trailers_read"] < first, final_half=2*c["trailers_read"] < done)
    else:
        delay = c["dispatch"]-c["poll_end"]
        require(delay > 0 and c["exhausted"] is not None, "dispatch interval")
        other_cpu, completed = work(c, event, siblings)
        row.update(first_half=2*delay > first, final_half=2*delay > done, delay=delay,
                   resume=c["resumed"]-c["dispatch"], sibling_cpu=other_cpu,
                   cpu_pct=100*other_cpu/delay, count=len(siblings), completed=completed)
    return row


def replay(data, records, events, anchor):
    require(data["anchor"] == anchor, "wrong capture")
    groups = {"deferred": [], "after read": []}
    native = (r for r in records[1:-1] if r["job"][2:] == ["native", "trace"])
    for r, (block, ranks, rows) in zip(native, data["launches"], strict=True):
        final = dict(ranks)
        require(old.natural(block) and block == r["job"][0] and len(final) == len(ranks) == len(r["tail"])
                and all(old.natural(k) and k % 2 and k < 2*r["ok"] and old.natural(v) and 0 < v <= r["duration"]
                        for k, v in final.items()) and ranks == sorted(ranks, key=lambda p: (-p[1], p[0])),
                "launch or completion ranks")
        for c, item in zip(cohort(r), rows, strict=True):
            event = events.get((block, c["sid"]))
            groups["deferred" if event else "after read"].append(measure(c, item, event, final))
    return groups


def report(name, data, sources):
    groups = replay(data, *sources)
    launches = [r for r in sources[0][1:-1] if r["job"][2:] == ["native", "trace"]]
    print(name, "traced native launches, median first and final p99 µs",
          *(f"{median(r['latency'][k] for r in launches)/1000:.3f}" for k in (1, 3)))
    for label, rows in groups.items():
        print(name, label, len(rows), "calls")
        for k in ("first_half", "final_half", "final_tail", "three_writes"):
            print(k, sum(r[k] for r in rows))
        if label == "deferred":
            for k in ("count", "completed", "cpu_pct"):
                values = [r[k] for r in rows]
                print(k, "nonzero", sum(map(bool, values)), "median", round(median(values), 2))
        print("median µs", *(f"{k}={median(r[k] for r in rows)/1000:.2f}"
              for k in ("cpu", "write_lo", "write_hi", "trailer_gap", "delay", "resume", "sibling_cpu")
              if k in rows[0]))


if __name__ == "__main__":
    if len(sys.argv) not in (1, 3):
        sys.exit("usage: dispatch.py [RAW_DIRECTORY NEW_OUTPUT_DIRECTORY]")
    for name in ("results", "repeat"):
        sources = anchors(name)
        if len(sys.argv) == 1:
            with gzip.open(HERE/f"{name}.gz", "rt") as f:
                report(name, json.load(f), sources)
        else:
            data = export(Path(sys.argv[1])/f"{name}-raw.gz", *sources)
            report(name, data, sources)
            encoded = json.dumps(data, separators=(",", ":"), allow_nan=False).encode()
            with (Path(sys.argv[2])/f"{name}.gz").open("xb") as out:
                out.write(gzip.compress(encoded, mtime=0))
