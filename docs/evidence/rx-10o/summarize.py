"""Validate RX-10o raw joins once. Retain per-launch results and the slowest 1%."""
import argparse
from collections import defaultdict
import gzip
import json
from math import ceil, isclose
from pathlib import Path
from re import fullmatch
from statistics import median

from run import PIN, FIRST, TOTAL, check, schedule, require

TIMES = ("queued popped admitted first handler submitted encoded header_start header_end "
         "data_start data_end frame_start frame_end decoded done").split()
EXTRA = {"request_data": 1, "producer": 13, "gate": 14, "exhausted": 15,
         "poll_end": 32, "dispatch": 22, "resumed": 33}
COLUMNS = ["sid", *TIMES, *EXTRA, "polls", "active_ns"]
METRICS = ["first_p50", "first_p99", "done_p50", "done_p99"]
NAMES = ("stock", "repeat", "trace")


def natural(v):
    return type(v) is int and v >= 0


def header(cfg):
    h = cfg["hashes"]
    require(cfg["pin"] == PIN and cfg["workers"] == 2 and set(h) == {"stock", "obs", "socket.so"}
            and len(set(h.values())) == 3 and all(fullmatch("[a-f0-9]{64}", v) for v in h.values()),
            "source or build fingerprints")
    require(natural(cfg["count"]) and 0 < cfg["count"] <= 16384 and natural(cfg["blocks"])
            and 0 < cfg["blocks"] <= 12 and type(cfg["trace_only"]) is bool, "configuration")
    return {k: cfg[k] for k in ("pin", "hashes", "workers", "count", "blocks", "trace_only")}


def compact(row, job, n):
    calls = check(row, job, n)  # Includes every socket, stream, clock and native wake check.
    m = row["metrics"]
    latencies = [m[key][p + "_nanos"] for key in (FIRST, TOTAL) for p in ("p50", "p99")]
    result = dict(job=job, ok=m["successful_rpcs"], duration=m["duration_nanos"],
                  qps=m["throughput_qps"], latency=latencies, joined=0)
    if not calls:
        return result
    raw = row["raw"]
    native = job[2] == "native"
    tail = []
    ids = {c["sid"] for c in calls}
    for c in calls:
        s = raw["streams"][c["sid"] // 2]
        start = c["start"]
        tail.append([c["sid"], *(c[k] - start for k in TIMES),
                     *(s[i] - start if s[i] else None for i in EXTRA.values()), s[7], s[8]])
    # Keep the first excluded call's rank key, including the stream-ID tie break.
    boundary = min(((start - first, sid) for sid, start, first, _ in raw["clients"]
                    if sid not in ids), default=None)
    result.update(joined=len(raw["clients"]), tail=tail,
                  boundary=[boundary[1], -boundary[0]] if boundary else None,
                  deferred=sum(bool(s[15]) for s in raw["streams"]) if native else None,
                  tail_deferred=sum(c["deferred"] for c in calls) if native else None)
    return result


def line(log):
    text = log.readline()
    require(text, "missing row or footer")
    return json.loads(text)


def export(path, dest):
    with gzip.open(path, "rt") as f:
        cfg = line(f)
        h = header(cfg)
        require(all(natural(x) for x in cfg["cpus"]) and len(set(cfg["cpus"])) == len(cfg["cpus"]) > 0,
                "CPU affinity")
        records = [dict(h, cpus=cfg["cpus"], offsets_ns=COLUMNS, latency_ns=METRICS)]
        for job in schedule(cfg["blocks"], cfg["trace_only"]):
            records.append(compact(line(f), job, cfg["count"]))
        records.append(dict(throttles=line(f)["end"]["nr_throttled"] - cfg["begin"]["nr_throttled"]))
        require(not f.read(), "extra raw rows")
    validate(records)
    data = "".join(json.dumps(r, separators=(",", ":"), allow_nan=False) + "\n" for r in records).encode()
    if dest.suffix == ".gz":
        data = gzip.compress(data, mtime=0)
    with dest.open("xb") as f:
        f.write(data)


def unpack(r, job, n):
    mode, native = job[3], job[2] == "native"
    p, q, u, v = r["latency"]
    require(r["job"] == job and r["ok"] == n and natural(r["duration"]) and r["duration"] > 0
            and isclose(r["qps"], n * 1e9 / r["duration"]) and all(map(natural, r["latency"]))
            and 0 < p <= q <= v and p <= u <= v, "job or metrics")
    if mode != "trace":
        require(r["joined"] == 0 and not {"tail", "deferred", "tail_deferred", "boundary"} & r.keys(),
                "unexpected stock trace")
        return []
    require(r["joined"] == n and len(r["tail"]) == ceil(n / 100), "join count")
    rows = [dict(zip(COLUMNS, values, strict=True)) for values in r["tail"]]
    ids, ranks = set(), []
    for c in rows:
        sid = c["sid"]
        require(natural(sid) and sid % 2 == 1 and sid < 2 * n and sid not in ids, "identity")
        ids.add(sid)
        ranks.append((-c["decoded"], sid))
        require(all(natural(c[k]) for k in TIMES + ["polls", "active_ns"])
                and all(c[k] is None or natural(c[k]) for k in EXTRA), "offset")
        require(0 <= c["queued"] <= c["popped"] <= c["admitted"] <= c["first"] <= c["handler"]
                <= c["submitted"] <= c["encoded"] <= c["header_start"] <= c["data_start"]
                <= c["frame_start"] <= c["decoded"] <= c["done"], "call order")
        require(c["header_start"] <= c["header_end"] <= c["data_end"] <= c["frame_end"]
                and c["data_start"] <= c["data_end"] and c["frame_start"] <= c["frame_end"],
                "write intervals")
        require(c["polls"] > 0 and 0 < c["active_ns"] <= c["submitted"] - c["first"]
                and c["queued"] <= c["request_data"] <= c["handler"]
                and c["handler"] <= c["producer"] <= c["data_start"], "service order")
        require((c["gate"] is not None) == native, "native handler budget")
        if native:
            require(c["first"] <= c["gate"] <= c["handler"], "gate")
        if c["exhausted"] is not None:
            require(native and c["polls"] >= 2 and c["gate"] <= c["exhausted"]
                    <= c["poll_end"] <= c["resumed"] <= c["handler"]
                    and c["exhausted"] <= c["dispatch"], "deferred poll")
        else:
            require(all(c[k] is None for k in ("poll_end", "resumed", "dispatch")), "spurious wake")
    require(sorted(ranks) == ranks, "first decode order")
    require((r["boundary"] is None) == (n == len(rows)), "boundary")
    if r["boundary"] is not None:
        sid, latency = r["boundary"]
        require(natural(sid) and sid % 2 == 1 and sid < 2 * n and sid not in ids
                and natural(latency) and ranks[-1] < (-latency, sid), "tail cutoff")
    if native:
        size = sum(c["exhausted"] is not None for c in rows)
        require(natural(r["deferred"]) and size == r["tail_deferred"]
                and 0 <= r["deferred"] - size <= n - len(rows), "deferred counts")
    else:
        require(r["deferred"] is r["tail_deferred"] is None, "unobserved Tonic budget")
    return rows


def validate(records):
    cfg = records[0]
    header(cfg)
    require(cfg["offsets_ns"] == COLUMNS and cfg["latency_ns"] == METRICS
            and natural(records[-1]["throttles"]), "schema or counters")
    groups, tails = defaultdict(list), defaultdict(list)
    jobs = schedule(cfg["blocks"], cfg["trace_only"])
    for row, job in zip(records[1:-1], jobs, strict=True):
        groups[tuple(job[1:])].append(row)
        tails[tuple(job[1:3])].extend(unpack(row, job, cfg["count"]))
    return groups, tails


def attribution(c):
    return dict(first=c["decoded"], before_queue=c["queued"], queue=c["admitted"] - c["queued"],
                ready=c["first"] - c["admitted"], service=c["submitted"] - c["first"],
                encode=c["encoded"] - c["submitted"], header_write=c["header_start"] - c["encoded"],
                data_write=c["data_start"] - c["header_start"], frame=c["frame_start"] - c["data_start"],
                client_min=max(0, c["decoded"] - c["frame_end"]), client_max=c["decoded"] - c["frame_start"],
                completion=c["done"] - c["decoded"])


def server_pairs(native, tonic):
    """Paired throughput and latency ratios. Larger favors the native server."""
    pairs = []
    for a, b in zip(native, tonic, strict=True):
        require(a["job"][:2] == b["job"][:2] and a["job"][3] == b["job"][3]
                and a["job"][2] == "native" and b["job"][2] == "tonic", "server pair")
        pairs.append((b["latency"][1] / a["latency"][1], b["latency"][3] / a["latency"][3],
                      a["qps"] / b["qps"]))
    return pairs


def report(path):
    with (gzip.open if path.suffix == ".gz" else open)(path, "rt") as f:
        records = [json.loads(t) for t in f]
    groups, tails = validate(records)
    print("Throttles", records[-1]["throttles"])
    print("Launch medians (first and completion p99 µs, RPC/s)")
    for key, rows in sorted(groups.items()):
        print(*key, *(round(median(r["latency"][i] for r in rows) / 1000, 2) for i in (1, 3)),
              round(median(r["qps"] for r in rows)))
    if not records[0]["trace_only"]:
        print("Native vs Tonic, paired first p99, completion p99, RPC/s (median, wins, >=1.5x)")
        for depth in (1, 8):
            for arm in ("stock", "repeat"):
                pairs = server_pairs(groups[depth, "native", arm], groups[depth, "tonic", arm])
                print(depth, arm, *((round(median(v), 3), sum(x > 1 for x in v),
                                     sum(x >= 1.5 for x in v)) for v in zip(*pairs)))
    for key, calls in sorted(tails.items()):
        if not records[0]["trace_only"]:
            base, repeat, trace = (groups[key + (name,)] for name in NAMES)
            for label, runs in (("repeat/stock", repeat), ("trace/stock", trace)):
                def ratio(r):
                    return r["latency"][1], r["latency"][3], r["qps"]
                pairs = [[a/b for a, b in zip(ratio(r), ratio(s))] for r, s in zip(runs, base, strict=True)]
                print(*key, label, "first p99, completion p99, RPC/s median [range]",
                      *(f"{median(v):.3f} [{min(v):.3f},{max(v):.3f}]" for v in zip(*pairs)))
        rows = groups[key + ("trace",)]
        print(*key, "joined", sum(r["joined"] for r in rows), "tail", len(calls),
              "write returns after decode", sum(c["frame_end"] > c["decoded"] for c in calls))
        if key[1] == "native":
            waits = [c["resumed"] - c["poll_end"] for c in calls if c["exhausted"] is not None]
            print("deferred total", sum(r["deferred"] for r in rows), "in tail", len(waits),
                  "repoll median µs", round(median(waits)/1000, 2) if waits else "-")
            for deferred in (False, True):
                subset = [attribution(c) for c in calls if (c["exhausted"] is not None) == deferred]
                if subset:
                    print("Deferred" if deferred else "No deferral", len(subset), "tail calls, medians µs",
                          " ".join(f"{k}={median(c[k] for c in subset)/1000:.2f}" for k in subset[0]))
        times = [attribution(c) for c in calls]
        print("Pooled first-decode tail medians µs",
              " ".join(f"{name}={median(row[name] for row in times)/1000:.2f}" for name in times[0]))


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--report", type=Path)
    args.add_argument("paths", nargs="*", type=Path)
    opts = args.parse_args()
    if opts.report and not opts.paths:
        report(opts.report)
    elif len(opts.paths) == 2 and not opts.report:
        export(*opts.paths)
    else:
        args.error("supply RAW.jsonl.gz COMPACT.jsonl.gz, or --report COMPACT.jsonl.gz")
