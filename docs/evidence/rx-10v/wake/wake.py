"""RX-10v. Reuse RX-10t and change only the traced server for the clock comparison."""
import argparse
from bisect import bisect_right
from collections import defaultdict
from hashlib import sha256
import gzip
import json
import os
from pathlib import Path
from re import fullmatch
import resource
from statistics import median
import struct
import sys
from types import SimpleNamespace
from unittest.mock import patch

sys.path.insert(0, "docs/evidence/rx-10t/reader")
import reader
from reader import channel, old, require, run

ARMS = ("stock", "repeat", "trace", "wake")
MARKS = struct.Struct("<45Q")
FIELDS = ("sid start end_before poll_end end_cpu end_tid dispatch_before dispatch "
          "dispatch_cpu dispatch_tid resumed resume_tid").split()


def jobs(blocks):
    # Rotate each arm through every position and alternate the first server.
    for b in range(blocks):
        for i, arm in enumerate(ARMS[b:] + ARMS[:b]):
            peers = ("native", "tonic") if (b + i // 2) % 2 == 0 else ("tonic", "native")
            for peer in peers:
                yield arm, [b, 8, peer, "trace" if arm == "wake" else arm]


def read(*args):
    with patch.object(channel, "MARKS", MARKS):
        raw = channel.read(*args)
    raw["cpu"] = [row[5:] for row in raw["channel"]]
    raw["channel"] = [row[:5] for row in raw["channel"]]
    return raw


def launch(build, probe, binary, arm, job, count):
    if arm != "wake":
        with patch.object(run, "read", channel.read):
            return reader.launch(build, job, count, probe)
    server, _ = run.commands(job, count)
    real = run.subprocess

    def replace_server(argv, **kwargs):
        require(argv == [build / "obs", *server[1:]] and server[1] == "load-server", "server argv")
        return real.Popen([binary, *argv[1:]], **kwargs)

    # Leave the client's actual subprocess.run and its RX-10t guards intact.
    wrapper = SimpleNamespace(Popen=replace_server, run=real.run, PIPE=real.PIPE, DEVNULL=real.DEVNULL)
    with patch.object(run, "read", read), patch.object(run, "subprocess", wrapper):
        return reader.launch(build, job, count, probe)


def child_cpu_us():
    # Client and server are the only two children in each measured launch.
    r = resource.getrusage(resource.RUSAGE_CHILDREN)
    return round((r.ru_utime + r.ru_stime) * 1e6)


def capture(build, probe, binary, dest, smoke):
    count, blocks = (128, 1) if smoke else (2048, 4)
    require(not os.environ.get("LD_PRELOAD") and not any(k.startswith(("RX10", "RX_CLIENT_", "RX_STEPS"))
            for k in os.environ), "observer environment")

    def hashes():
        return dict(hashes=run.hashes(build), client_probe=sha256(probe.read_bytes()).hexdigest(),
                    server_probe=sha256(binary.read_bytes()).hexdigest())

    pins = hashes()
    cfg = dict(pin=run.PIN, **pins, cpus=sorted(os.sched_getaffinity(0)), workers=2,
               count=count, blocks=blocks, trace_only=False, begin=run.compare.cpu())
    with gzip.open(dest, "xt", compresslevel=3) as log:
        def emit(row):
            log.write(json.dumps(row, separators=(",", ":")) + "\n")
            log.flush()
        emit(cfg)
        for arm, job in jobs(blocks):
            start = child_cpu_us()
            row = launch(build, probe, binary, arm, job, count)
            row["launch_cpu_us"] = child_cpu_us()-start
            row["arm"] = arm
            record = compact(row, arm, job, count)
            print(job[0], job[2], arm, *record["latency"][1::2], "clocks", len(record.get("clocks", ())),
                  flush=True)
            emit(row)
            del row
        require(hashes() == pins, "executables changed")
        emit(dict(end=run.compare.cpu()))


def clocks(raw):
    polls = raw["polls"]
    begins = [p[14] for p in polls]

    def owner(t):
        i = bisect_right(begins, t) - 1
        require(i >= 0 and t <= polls[i][15], "outside connection poll")
        return polls[i][16]

    selected = []
    for s, extra, client in zip(raw["streams"], raw["cpu"], raw["clients"], strict=True):
        require(len(extra) == 6 and all(map(old.natural, extra)), "clock fields")
        if not s[15]:
            require(not any(extra), "unexpected clock sample")
            continue
        a, cpu_a, tid_a, b, cpu_b, tid_b = extra
        require(s[24] <= min(a, b) and owner(s[32]) == tid_a, "registration or poll owner")
        selected.append([*client[:2], a, s[32], cpu_a, tid_a, b, s[22], cpu_b, tid_b,
                         s[33], owner(s[33])])
    return selected


def compact(row, arm, job, count):
    require(row["arm"] == arm and ("cpu" in row.get("raw", {})) == (arm == "wake"), "arm")
    record = reader.compact(row, job, count)
    m = row["metrics"]
    require(m["offered_rpcs"] == m["dispatched_rpcs"] == m["completed_rpcs"] == count
            and not any(m[k] for k in ("failed_rpcs", "queue_overflows", "status_errors",
                                      "timeouts", "unfinished_rpcs", "unstarted_rpcs")), "loss or error")
    record.update(arm=arm, launch_cpu_us=row["launch_cpu_us"])
    if record["joined"]:
        record["writes"] = sum(c[4] > 0 for c in row["raw"]["calls"])
    if arm == "wake":
        record["clocks"] = clocks(row["raw"])
        check(record, count)
    return record


def check(record, count):
    """Check timing on each worker separately. Migrated samples never subtract CPU."""
    rows = record["clocks"]
    require(len(rows) == (record["deferred"] or 0), "missing or unexpected deferral")
    tail = {c[0]: dict(zip(old.COLUMNS, c, strict=True)) for c in record["tail"]}
    expected = {sid for sid, c in tail.items() if c["exhausted"] is not None}
    last = 0
    by_tid = defaultdict(list)
    for row in rows:
        sid, start, a, end, ca, ta, b, dispatch, cb, tb, resumed, tr = row
        require(all(type(v) is int and v > 0 for v in row) and last < sid < 2*count and sid % 2
                and start <= a <= end <= resumed and start <= b <= dispatch, "clock order or ID")
        last = sid
        by_tid[ta].append((a, end, ca))
        by_tid[tb].append((b, dispatch, cb))
        if sid in tail:
            c = tail[sid]
            require(sid in expected and start + c["exhausted"] <= min(a, b)
                    and [start + c[k] for k in ("poll_end", "dispatch", "resumed")]
                    == [end, dispatch, resumed], "tail clock mismatch")
            expected.remove(sid)
    require(not expected, "missing tail deferral")
    for events in by_tid.values():
        ordered = sorted(events)
        for (_, end, cpu), (start, _, after) in zip(ordered, ordered[1:]):
            require(end <= start and cpu <= after, "thread clock overlap or reversal")
    return rows


def validate(records):
    cfg = records[0]
    require((cfg["count"], cfg["blocks"]) in [(2048, 4), (128, 1)] and not cfg["trace_only"]
            and cfg["clock_fields"] == FIELDS and fullmatch("[a-f0-9]{64}", cfg["server_probe"])
            and len(set([cfg["server_probe"], cfg["client_probe"], *cfg["hashes"].values()])) == 5,
            "configuration or binary fingerprints")
    schedule = [*jobs(cfg["blocks"])]
    with patch.object(reader, "schedule", lambda *_: (job for _, job in schedule)):
        reader.validate(records)
    for r, (arm, job) in zip(records[1:-1], schedule, strict=True):
        require(old.natural(r["launch_cpu_us"]) and r["launch_cpu_us"] > 0, "launch CPU")
        require(r["arm"] == arm and r["job"] == job and ("clocks" in r) == (arm == "wake"),
                "clock arm or schedule")
        require(("writes" in r) == bool(r["joined"]) and
                (not r["joined"] or old.natural(r["writes"]) and r["writes"] > 0), "traced writes")
        if arm == "wake":
            check(r, cfg["count"])


def export(source, dest):
    with gzip.open(source, "rt") as f:
        cfg = old.line(f)
        rows = [dict(old.header(cfg), cpus=cfg["cpus"], client_probe=cfg["client_probe"],
                     server_probe=cfg["server_probe"], clock_fields=FIELDS,
                     offsets_ns=old.COLUMNS, latency_ns=old.METRICS,
                     events_ns=channel.EVENTS, reads_ns=reader.READS)]
        for arm, job in jobs(cfg["blocks"]):
            rows.append(compact(old.line(f), arm, job, cfg["count"]))
        rows.append(dict(throttles=old.line(f)["end"]["nr_throttled"]-cfg["begin"]["nr_throttled"]))
        require(not f.read(), "extra capture rows")
    validate(rows)
    data = "".join(json.dumps(r, separators=(",", ":"), allow_nan=False)+"\n" for r in rows)
    with dest.open("xb") as f:
        f.write(gzip.compress(data.encode(), mtime=0))


def interval(row):
    _, _, a, end, ca, ta, b, dispatch, cb, tb, _, _ = row
    if ta != tb or b <= end:
        return None
    cpu = cb - ca
    wall = dispatch - end
    return dict(wall=wall, cpu=cpu, lower=cpu/(dispatch-a), share=cpu/wall,
                upper=cpu/(b-end), width=end-a+dispatch-b)


def merge(rows):
    """Union of waits within a single launch, keeping CPU clocks separate by TID."""
    by_tid = defaultdict(list)
    for row in rows:
        if interval(row) is not None:
            by_tid[row[5]].append((row[3], row[4], row[7], row[8]))
    for spans in by_tid.values():
        ordered = iter(sorted(spans))
        start, first, end, last = next(ordered)
        for a, ca, b, cb in ordered:
            if a > end:
                yield end-start, last-first
                start, first, end, last = a, ca, b, cb
            elif (b, cb) > (end, last):
                end, last = b, cb
        yield end-start, last-first


def summarize(name, rows):
    values = [v for row in rows if (v := interval(row)) is not None]
    moved = sum(r[5] != r[9] for r in rows)
    print(name, len(rows), "changed TID exit to wake", moved,
          "exit to repoll", sum(r[5] != r[11] for r in rows),
          "unresolved wall order on same thread", len(rows)-len(values)-moved)
    if not values:
        return
    print("  median µs", *(f"{k}={median(v[k] for v in values)/1000:.3f}"
                            for k in ("wall", "cpu", "width")))
    print("  median CPU %", *(f"{k}={100*median(v[k] for v in values):.2f}"
                               for k in ("lower", "share", "upper")),
          "lower >50%", sum(v["lower"] > .5 for v in values),
          ">90%", sum(v["lower"] > .9 for v in values),
          ">100%", sum(v["lower"] > 1 for v in values))


def report(path):
    records = channel.load(path)
    validate(records)
    print(path.name, "throttles", records[-1]["throttles"], "successful",
          sum(r["ok"] for r in records[1:-1]), "joined", sum(r["joined"] for r in records[1:-1]))
    groups = defaultdict(list)
    events, later, merged = [], [], []
    for r in records[1:-1]:
        _, _, peer, _ = r["job"]
        groups[peer, r["arm"]].append(r)
        if peer == "native" and r["arm"] == "wake":
            selected = {c[0] for c in r["tail"] if c[0] > 15}
            events.extend(r["clocks"])
            slow = [c for c in r["clocks"] if c[0] in selected]
            later.extend(slow)
            merged.extend(merge(slow))
            low = defaultdict(list)
            for c in slow:
                if (v := interval(c)) is not None and v["upper"] < .5:
                    low[c[5]].append(c)
            for tid, rows in low.items():
                common = min(c[7] for c in rows)-max(c[3] for c in rows)
                print("CPU upper <50%, block", r["job"][0], "TID", tid,
                      "stream IDs", [c[0] for c in rows], "shared ns", max(0, common))
    for peer in ("native", "tonic"):
        for arm in ARMS:
            rows = groups[peer, arm]
            print(peer, arm, "median µs first/final p99, QPS, launch CPU µs/RPC",
                  *(round(median(r["latency"][k] for r in rows)/1000, 2) for k in (1, 3)),
                  round(median(r["qps"] for r in rows)),
                  round(median(r["launch_cpu_us"]/r["ok"] for r in rows), 2))
            if rows[0]["joined"]:
                print("  positive server writes", sum(r["writes"] for r in rows), "for",
                      sum(r["joined"] for r in rows), "RPCs")
        for arm, ref in (("repeat", "stock"), ("trace", "stock"), ("wake", "stock"), ("wake", "trace")):
            pairs = list(zip(groups[peer, arm], groups[peer, ref], strict=True))
            ratios = [[a["latency"][k]/b["latency"][k] for k in (1, 3)]
                      + [a["qps"]/b["qps"], a["launch_cpu_us"]/b["launch_cpu_us"]] for a, b in pairs]
            print(peer, arm+"/"+ref, "paired first/final p99, QPS, launch CPU",
                  *(f"{median(v):.3f} [{min(v):.3f},{max(v):.3f}]" for v in zip(*ratios)))
    native = groups["native", "wake"]
    later_calls = [(dict(zip(old.COLUMNS, values, strict=True)), dict(zip(reader.READS, reads, strict=True)))
                   for r in native for values, reads in zip(r["tail"], r["reads"], strict=True)
                   if values[0] > 15]
    late = [c for c, reads in later_calls if c["exhausted"] is None and 2*reads["frame_read"] < c["decoded"]]
    print("Native wake tail after first eight", len(later_calls), "deferred", len(later),
          "nondeferred with over half after frame read", len(late))
    summarize("All native deferrals", events)
    summarize("Slowest 1%, excluding first eight", later)
    if merged:
        wall, cpu = (sum(x) for x in zip(*merged))
        print("Merged later tail waits by launch and worker", len(merged),
              "wall ns", wall, "CPU ns", cpu, "share %", round(100*cpu/wall, 2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    p = sub.add_parser("capture")
    for field in ("build", "probe", "binary", "dest"):
        p.add_argument(field, type=Path)
    p.add_argument("--smoke", action="store_true")
    p = sub.add_parser("compact")
    p.add_argument("source", type=Path)
    p.add_argument("dest", type=Path)
    sub.add_parser("report").add_argument("source", type=Path)
    args = parser.parse_args()
    if args.action == "capture":
        capture(args.build.resolve(), args.probe.resolve(), args.binary.resolve(), args.dest, args.smoke)
    elif args.action == "compact":
        export(args.source, args.dest)
    else:
        report(args.source)
