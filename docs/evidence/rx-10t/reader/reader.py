"""RX-10t. Match server HTTP/2 writes to native client reads on one connection."""
import argparse
from bisect import bisect_left, bisect_right
from collections import defaultdict
import gzip
import json
from pathlib import Path
from re import fullmatch
from statistics import median
import sys
import tempfile
from unittest.mock import patch

sys.path[:0] = ["docs/evidence/rx-10q", "docs/evidence/rx-10p"]
import channel
from channel import old, pair, require, run
import requests_trace as fixture

ALL_JOBS = run.schedule
READS = ["sid", "payload_begin", "payload_end", "frame_begin", "frame_read", "trailers_read"]


def schedule(blocks, trace_only):
    return (j for j in ALL_JOBS(blocks, trace_only) if j[1] == 8)


def check(c, reads):
    sid, start, payload, begin, end, trailers = reads
    # A read can start before the write and return before the sender times
    # its return. Only order a write's start against the matching read's end.
    require(all(type(x) is int for x in reads) and sid == c["sid"], "read clock or stream ID")
    require(start <= payload <= end <= c["decoded"] and begin <= end <= trailers <= c["done"]
            and ((start, payload) == (begin, end) or payload <= begin)
            and c["data_start"] <= payload and c["frame_start"] <= end, "read or decode order")


def events(reads, raw, count):
    """Check byte coverage across both sockets. No nearest-time matching."""
    incoming, sent = reads["frames"], raw["frames"]
    require(reads["connects"] == raw["accepts"] == 1 and incoming == sent[:len(incoming)]
            and list(map(tuple, sent[len(incoming):])) in ([], [(0, 8, 7, 0)]),
            "read and write frames disagree")
    boundaries = pair.boundaries(reads, count)
    calls = reads["calls"]
    writes = [w for w in raw["calls"] if w[4] > 0]
    offsets = [w[2] + w[4] for w in writes]
    for r in calls:
        require(r[7] in (1, 2, 3), "unexpected read function")
        if r[4] > 0:
            j = bisect_left(offsets, r[2]+r[4])
            require(j < len(writes) and writes[j][0] <= r[1], "read before matching write")
    out = {}
    for sid, (_, _, first, complete, last) in boundaries.items():
        a, b, t = calls[first], calls[complete], calls[last]
        key, start, decoded, done = raw["clients"][sid//2]
        require(sid == key and b[1] <= decoded <= done and t[1] <= done, "client stream or late read")
        out[sid] = [sid, *(v-start for v in (a[0], a[1], b[0], b[1], t[1]))]
    return out


def launch(out, job, n, probe):
    if job[-1] != "trace":
        return run.launch(out, job, n)
    original = run.subprocess.run
    with tempfile.TemporaryFile() as trace:
        fd = trace.fileno()
        trace.truncate(32 + (16*n + 1024)*pair.wire.CALL.size + (12*n + 512)*pair.wire.FRAME.size)

        def measured(argv, **kwargs):
            require(argv[0] == out / "obs" and argv[1:-1] == run.commands(job, n)[1][1:]
                    and argv[-1].startswith("--server_addr=127.0.0.1:"), "client arguments")
            kwargs["env"] = dict(kwargs["env"], LD_PRELOAD=str(probe), RX10T_TRACE_FD=str(fd))
            return original(argv, pass_fds=(fd,), **kwargs)
        # run.launch uses Popen for the server. Only the client uses run().
        with patch.object(run.subprocess, "run", measured):
            row = run.launch(out, job, n)
        row["reads"] = fixture.read_writes(trace)  # Shared socket record format.
        events(row["reads"], row["raw"], n)
        return row


def capture(build, probe, dest, count, blocks, trace_only):
    with patch.object(run, "schedule", schedule), patch.object(run, "read", channel.read), \
         patch.object(run, "join", channel.join), patch.object(fixture, "launch", launch):
        fixture.capture(build.resolve(), probe.resolve(), dest, count, blocks, trace_only)


def progress(raw, tail, reads):
    """Other first decodes strictly after this frame read and before this decode."""
    clients = raw["clients"]
    ordered = sorted((decoded, sid, start) for sid, start, decoded, _ in clients)
    times = [q[0] for q in ordered]
    result = []
    for values, event in zip(tail, reads, strict=True):
        sid = values[0]
        _, start, end, _ = clients[sid//2]
        lo = bisect_right(times, start+event[4])
        hi = bisect_left(times, end)
        result.append([sid, [[other, begin-start, done-start] for done, other, begin in ordered[lo:hi]]])
    return result


def check_peers(c, record, n):
    sid, peers = record
    require(type(sid) is int and c["sid"] == sid and isinstance(peers, list), "peer stream")
    seen = {sid}
    last = (0, 0)
    for other, start, end in peers:
        require(old.natural(other) and other % 2 and other < 2*n and other not in seen
                and type(start) is int and old.natural(end) and start <= end
                and c["frame_read"] < end < c["decoded"] and last < (end, other), "peer timing")
        seen.add(other)
        last = (end, other)
    return peers


def compact(row, job, n):
    require(("reads" in row) == (job[3] == "trace"), "missing or unexpected reads")
    record = channel.compact(row, job, n)
    if record["joined"]:
        reads = events(row["reads"], row["raw"], n)
        record["reads"] = [reads[c[0]] for c in record["tail"]]
        record["peers"] = progress(row["raw"], record["tail"], record["reads"])
    return record


def validate(records):
    cfg = records[0]
    require(fullmatch("[0-9a-f]{64}", cfg["client_probe"]) and cfg["reads_ns"] == READS, "schema")
    with patch.object(old, "schedule", schedule):
        channel.validate(records)
    groups = defaultdict(list)
    for r in records[1:-1]:
        _, depth, peer, mode = r["job"]
        require(("reads" in r) == ("peers" in r) == (mode == "trace") and depth == 8, "read group")
        if mode == "trace":
            for tail, reads, peers in zip(r["tail"], r["reads"], r["peers"], strict=True):
                c = dict(zip(old.COLUMNS, tail, strict=True))
                check(c, reads)
                c.update(zip(READS, reads, strict=True))
                c.update(peers=check_peers(c, peers, cfg["count"]), block=r["job"][0])
                groups[peer, c["exhausted"] is not None, c["sid"] <= 15].append(c)
    return groups


def export(src, dst):
    with gzip.open(src, "rt") as f:
        cfg = old.line(f)
        rows = [dict(old.header(cfg), cpus=cfg["cpus"], client_probe=cfg["client_probe"],
                     offsets_ns=old.COLUMNS, latency_ns=old.METRICS, events_ns=channel.EVENTS,
                     reads_ns=READS)]
        for job in schedule(cfg["blocks"], cfg["trace_only"]):
            rows.append(compact(old.line(f), job, cfg["count"]))
        rows.append(dict(throttles=old.line(f)["end"]["nr_throttled"]-cfg["begin"]["nr_throttled"]))
        require(not f.read(), "extra raw rows")
    validate(rows)
    text = "".join(json.dumps(r, separators=(",", ":"), allow_nan=False)+"\n" for r in rows)
    with dst.open("xb") as f:
        f.write(gzip.compress(text.encode(), mtime=0))


def intervals(c):
    # Partition the interval *after* the sender records its return. The
    # receiver may already have read or decoded the frame by that point.
    write = c["frame_end"]
    enter = max(write, c["frame_begin"])
    read = max(write, c["frame_read"])
    done = max(write, c["decoded"])
    return dict(first=c["decoded"], after_write=done-write, until_read=enter-write,
                in_read=read-enter, after_read=done-read,
                read_to_decode=c["decoded"]-c["frame_read"],
                payload_to_frame=c["frame_read"]-c["payload_end"])


def report(path):
    records = channel.load(path)
    groups = validate(records)
    print("Throttles", records[-1]["throttles"], "all successes", sum(r["ok"] for r in records[1:-1]),
          "joins", sum(r["joined"] for r in records[1:-1]))
    with patch.object(old, "schedule", schedule):
        launches, _ = old.validate(records)
    if not records[0]["trace_only"]:
        for arm in ("stock", "repeat"):
            pairs = old.server_pairs(launches[8, "native", arm], launches[8, "tonic", arm])
            print(arm, "p99 first/final and QPS (larger favors pbrs), median, wins, >=1.5x",
                  *((round(median(v), 3), sum(x>1 for x in v), sum(x>=1.5 for x in v)) for v in zip(*pairs)))
        for peer in ("native", "tonic"):
            for arm in ("repeat", "trace"):
                pairs = list(zip(launches[8, peer, arm], launches[8, peer, "stock"], strict=True))
                print(peer, arm+"/stock first/final p99, QPS",
                      *(round(median(a["latency"][k]/b["latency"][k] for a,b in pairs), 3) for k in (1,3)),
                      round(median(a["qps"]/b["qps"] for a,b in pairs), 3))
    for key, calls in sorted(groups.items()):
        print(key[0], "deferred" if key[1] else "-", "first8" if key[2] else "later",
              len(calls), "read before write return", sum(c["frame_read"] < c["frame_end"] for c in calls))
        late = [c for c in calls if 2*(c["decoded"]-c["frame_read"]) > c["decoded"]]
        if late:
            counts = [len(c["peers"]) for c in late]
            fresh = [sum(start > c["frame_read"] for _, start, _ in c["peers"]) for c in late]
            print("over half after read, other first decodes", min(counts), median(counts), max(counts),
                  "of which started after read", min(fresh), median(fresh), max(fresh))
        rows = [intervals(c) for c in calls]
        post = [r for r in rows if 2*r["after_write"] > r["first"]]
        for name, data in (("all", rows), ("over half after write", post)):
            if data:
                print(name, len(data), "median µs", *(f"{k}={median(r[k] for r in data)/1000:.2f}"
                      for k in data[0]), "over half after read",
                      sum(2*r["read_to_decode"] > r["first"] for r in data))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    s = p.add_subparsers(dest="mode", required=True)
    t = s.add_parser("capture")
    for key in ("build", "probe", "output"):
        t.add_argument(key, type=Path)
    t.add_argument("--count", type=int, choices=fixture.MAX, default=2048)
    t.add_argument("--blocks", type=int, choices=range(1, 7), default=6)
    t.add_argument("--trace-only", action="store_true")
    t = s.add_parser("compact")
    t.add_argument("raw", type=Path)
    t.add_argument("output", type=Path)
    s.add_parser("report").add_argument("output", type=Path)
    a = p.parse_args()
    if a.mode == "capture":
        capture(a.build, a.probe, a.output, a.count, a.blocks, a.trace_only)
    elif a.mode == "compact":
        export(a.raw, a.output)
    else:
        report(a.output)
