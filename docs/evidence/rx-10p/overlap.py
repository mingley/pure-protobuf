"""RX-10p. Validate complete RX-10o joins and retain the same first-decode tail."""
import argparse
from bisect import bisect_right
from collections import defaultdict
import gzip
import json
from pathlib import Path
from re import fullmatch
from statistics import median

from requests_trace import intervals, require, run, summarize as old

WRITE = ["headers_first", "headers_last_start", "headers_last_end", "request_start", "request_end"]
OLDER = ["sid", "depleted_poll_end", "resumed", "same_admission_poll"]


def union(spans, a, b):
    """Duration of the union inside [a,b). Multiple siblings may be parked at once."""
    total = 0
    for _, begin, end, _ in sorted(spans, key=lambda r: r[1]):
        total += max(0, min(end, b) - max(a, begin))
        a = max(a, end)
    return total


def siblings(raw, ids):
    starts = [p[14] for p in raw["polls"]]
    def owner(t):
        i = bisect_right(starts, t) - 1
        require(i >= 0 and t <= raw["polls"][i][15], "unknown owner")
        return i

    waits, retained, totals = [], {}, [0, 0, 0]
    for (sid, start, decode, _), s in zip(raw["clients"], raw["streams"], strict=True):
        if sid in ids:
            here = owner(s[3])
            retained[sid] = [[other, begin-start, end-start, int(here == poll)]
                             for other, begin, end, poll in waits if begin < decode and end > start]
        elif not s[15] and sid > 15:
            totals[0] += 1
            totals[1] += any(begin < decode and end > start for _, begin, end, _ in waits)
            totals[2] += any(begin < s[0] and end > start for _, begin, end, _ in waits)
        if s[15]:
            waits.append((sid, s[32], s[33], owner(s[32])))
    return retained, totals


def extract(row, job, n, measured):
    result = old.compact(row, job, n)
    traced = job[3] == "trace"
    require(("request" in row) == (traced and measured), "unexpected or missing request probe")
    if not traced:
        return result
    raw = row["raw"]
    requests = intervals(row["request"], raw, n) if measured else {}
    ids = {r[0] for r in result["tail"]}
    older, controls = siblings(raw, ids) if job[2] == "native" else ({}, None)
    result.update(request_joins=len(requests), controls=controls, follow=[])
    for r in result["tail"]:
        sid = r[0]
        start = raw["clients"][sid // 2][1]
        writes = [t-start for t in requests[sid]] if measured else None
        result["follow"].append([sid, writes, older.get(sid)])
    return result


def export(path, dest):
    with gzip.open(path, "rt") as f:
        cfg = old.line(f)
        h = old.header(cfg)
        probe = cfg.get("client_probe")
        rows = [dict(h, cpus=cfg["cpus"], offsets_ns=old.COLUMNS, latency_ns=old.METRICS,
                     client_probe=probe, writes=WRITE, older=OLDER)]
        for job in run.schedule(cfg["blocks"], cfg["trace_only"]):
            rows.append(extract(old.line(f), job, cfg["count"], probe is not None))
        rows.append(dict(throttles=old.line(f)["end"]["nr_throttled"] - cfg["begin"]["nr_throttled"]))
        require(not f.read(), "extra raw rows")
    validate(rows)
    data = "".join(json.dumps(r, separators=(",", ":"), allow_nan=False) + "\n" for r in rows)
    with dest.open("xb") as f:
        f.write(gzip.compress(data.encode(), mtime=0))


def validate(rows):
    old.validate(rows)
    h = rows[0]
    measure = h["client_probe"] is not None
    require(h["writes"] == WRITE and h["older"] == OLDER and
            (not measure or fullmatch("[0-9a-f]{64}", h["client_probe"])), "probe")
    grouped, background = defaultdict(list), defaultdict(list)
    for r in rows[1:-1]:
        _, depth, peer, mode = r["job"]
        native = peer == "native"
        if mode != "trace":
            require("follow" not in r and "controls" not in r and "request_joins" not in r, "stock")
            continue
        require(r["request_joins"] == (h["count"] if measure else 0), "request joins")
        if native:
            rest, overlaps, early = r["controls"]
            require(all(map(old.natural, r["controls"])) and early <= overlaps <= rest <= h["count"],
                    "background controls")
            background[depth].append(r["controls"])
        else:
            require(r["controls"] is None, "Tonic controls")
        for tail, (sid, writes, older) in zip(r["tail"], r["follow"], strict=True):
            c = dict(zip(old.COLUMNS, tail, strict=True))
            require(sid == c["sid"] and (older is not None) == native
                    and (writes is not None) == measure, "tail join")
            if measure:
                a, b, d, e, f = writes
                require(all(map(old.natural, writes)) and a <= b <= c["queued"]
                        and b <= e <= c["request_data"] and b <= d <= f and e <= f, "wire order")
                c.update(zip(WRITE, writes))
            if native:
                seen = set()
                for other, begin, end, shared in older:
                    require(0 < other < sid and other % 2 == 1 and other not in seen and
                            begin < end and begin < c["decoded"] and end > 0 and shared in (0, 1),
                            "older sibling")
                    seen.add(other)
                require(len(seen) <= r["deferred"] - int(c["exhausted"] is not None), "sibling count")
            c["older"] = older
            grouped[depth, peer, c["exhausted"] is not None, sid <= 15].append(c)
    return grouped, background


def report(path):
    with gzip.open(path, "rt") as f:
        rows = [json.loads(line) for line in f]
    grouped, background = validate(rows)
    print("Client request probe", bool(rows[0]["client_probe"]), "throttles", rows[-1]["throttles"])
    for key, group in sorted(grouped.items()):
        def us(fn):
            return round(median(fn(c) for c in group) / 1000, 2)
        print(*key[:2], "deferred" if key[2] else "-", "first8" if key[3] else "later", len(group),
              "start-to-queue, queue-to-admit, decode µs", us(lambda c: c["queued"]),
              us(lambda c: c["admitted"]-c["queued"]), us(lambda c: c["decoded"]))
        if key[1] == "native":
            print("  older overlaps [all/start→queue/queue→admit/admit→headers/headers→decode], shared poll",
                  *(sum(union(c["older"], c.get(a, 0), c[b]) > 0 for c in group)
                    for a, b in [(None,"decoded"), (None,"queued"), ("queued","admitted"),
                                 ("admitted","submitted"), ("submitted","decoded")]),
                  sum(any(o[3] for o in c["older"]) for c in group))
        if rows[0]["client_probe"]:
            print("  µs dispatch, HEADERS→queue bounds, request end, request→DATA bounds",
                  us(lambda c: c["headers_first"]),
                  us(lambda c: max(0, c["queued"]-c["headers_last_end"])),
                  us(lambda c: c["queued"]-c["headers_last_start"]),
                  us(lambda c: c["request_end"]),
                  us(lambda c: max(0, c["request_data"]-c["request_end"])),
                  us(lambda c: c["request_data"]-c["request_start"]),
                  "queued before request end", sum(c["queued"] < c["request_end"] for c in group))
    for depth, v in sorted(background.items()):
        print(depth, "native later non-deferred outside tail, overlapping, before queue",
              *map(sum, zip(*v)))


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("raw", type=Path, nargs="?")
    p.add_argument("compact", type=Path, nargs="?")
    p.add_argument("--report", type=Path)
    a = p.parse_args()
    if a.report:
        report(a.report)
    elif a.raw and a.compact:
        export(a.raw, a.compact)
        report(a.compact)
    else:
        p.error("supply RAW.gz COMPACT.gz, or --report COMPACT.gz")
