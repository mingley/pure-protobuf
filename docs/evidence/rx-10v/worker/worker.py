"""RX-10v. Locate writes within complete connection polls on the waiting worker."""
from collections import Counter
import gzip
from hashlib import sha256
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
WAKE = HERE.parent / "wake"
sys.path.insert(0, str(WAKE))
import wake
from wake import old, require


def windows(record):
    """Keep both CPU brackets from the extreme calls in each worker's union."""
    ids = {row[0] for row in record["tail"] if row[0] > 15}
    selected = [row for row in record["clocks"] if row[0] in ids]
    spans = []
    for row in sorted(selected, key=lambda r: (r[5], r[3])):
        require(wake.interval(row) is not None, "ambiguous wait")
        if not spans or row[5] != spans[-1][0][5] or row[3] > spans[-1][1][7]:
            spans.append([row, row])
        elif row[7] > spans[-1][1][7]:
            spans[-1][1] = row
    require(sorted((y[7]-x[3], y[8]-x[4]) for x, y in spans) == sorted(wake.merge(selected)),
            "different wait union")
    return spans


def anchors(name):
    path = WAKE / (name + ".gz")
    records = wake.channel.load(path)
    wake.validate(records)
    require(records[-1]["throttles"] == 0 and records[0]["count"] == 2048, "capture")
    return records, sha256(path.read_bytes()).hexdigest()


def project(raw, spans):
    calls = raw["calls"]
    frames = raw["frames"]
    labels = {(0, 0): "D", (1, 4): "H", (1, 5): "T"}
    parts = wake.reader.pair.K["partition"](calls, frames, raw["bytes"])
    # The original validator matches every readiness grant to its write by
    # order, enclosing poll and thread. Keep the frame IDs across split writes.
    wake.reader.pair.K["budget"](raw)
    turns = []
    i = 0
    for p in raw["polls"]:
        start, end, tid = p[14:]
        if any(a[5] == tid and a[3] < start and end < b[6] for a, b in spans):
            output = []
            for j in range(i, i+p[3]):
                ids = sorted({frames[k][0] for k, _, _ in parts[j]})
                streams = [[sid, raw["clients"][sid//2][1], raw["streams"][sid//2][0]]
                           for sid in ids if sid]
                kinds = [[sid, labels[kind, flags]] for k, _, _ in parts[j]
                         for sid, _, kind, flags in (frames[k],) if sid]
                output.append([*calls[j][:2], calls[j][5], 0 in ids, kinds, streams])
            turns.append([start, end, tid, p[3], output])
        i += p[3]
    return turns


def export(source, records, digest):
    blocks = []
    with gzip.open(source, "rt") as f:
        cfg = old.line(f)
        require(all(cfg[k] == v for k, v in records[0].items() if not k.endswith("_ns")
                    and k != "clock_fields"), "capture header")
        for r in records[1:-1]:
            row = old.line(f)
            require(wake.compact(row, r["arm"], r["job"], cfg["count"]) == r, "launch mismatch")
            if r["arm"] == "wake" and r["job"][2] == "native":
                blocks.append([r["job"][0], project(row["raw"], windows(r))])
            del row
        require(old.line(f)["end"]["nr_throttled"] == cfg["begin"]["nr_throttled"]
                and not f.read(), "raw footer")
    return dict(anchor=digest, blocks=blocks)


def measure(a, b, polls, count, observed):
    # The outer wall bracket maximizes possible time outside the measured
    # region. Only accept complete later polls inside the inner bracket.
    wall, cpu = b[7]-a[2], b[8]-a[4]
    require(0 <= cpu <= wall, "worker clocks")
    stats = Counter(windows=1, cpu=cpu, wall=wall)
    prev = a[3]
    for start, end, tid, n, writes in polls:
        require(all(map(old.natural, [start, end, tid, n])) and a[5] == tid and
                a[3] < start <= end < b[6] and prev <= start and n == len(writes), "poll")
        stats.update(polls=1, connection=end-start)
        prev = start
        previous_data = set()
        for lo, hi, worker, control, kinds, streams in writes:
            require(all(map(old.natural, [lo, hi, worker])) and tid == worker and prev <= lo <= hi <= end
                    and type(control) is bool and streams, "write")
            require(all(old.natural(sid) and label in ("H", "D", "T") for sid, label in kinds)
                    and sorted({sid for sid, _ in kinds}) == [s[0] for s in streams], "frame IDs")
            prev = hi
            last = 0
            for sid, started, queued in streams:
                require(all(map(old.natural, [sid, started, queued])) and last < sid < 2*count and
                        sid % 2 and 0 < started <= queued <= lo, "stream")
                require(observed.setdefault(sid, (started, queued)) == (started, queued), "stream changed")
                last = sid
            stats.update(writes=1, socket=hi-lo)
            if not control and all(label == "T" for _, label in kinds):
                stats.update(trailers=1)
                if all(sid in previous_data for sid, _ in kinds):
                    stats.update(adjacent=1, trailer_time=hi-lo)
            previous_data = {sid for sid, label in kinds if label == "D"}
            if not control and all(queued > a[3] for _, _, queued in streams):
                stats.update(later=1, queued_time=hi-lo)
                if all(started > a[3] for _, started, _ in streams):
                    stats.update(fresh=1, fresh_time=hi-lo)
        prev = end
    for key in ("connection", "socket", "queued_time", "fresh_time", "trailer_time"):
        outside = wall-stats[key]
        stats[key+"_min"] = max(0, cpu-outside)
        stats[key+"_sensitive"] = max(0, cpu-(101*outside+99)//100)
    return stats


def replay(packet, records, digest):
    require(packet["anchor"] == digest, "wrong capture")
    total = Counter()
    traced = (r for r in records[1:-1] if r["arm"] == "wake" and r["job"][2] == "native")
    for (block, turns), r in zip(packet["blocks"], traced, strict=True):
        require(block == r["job"][0] and all(x[1] <= y[0] for x, y in zip(turns, turns[1:])),
                "launch or poll order")
        observed = {}
        seen = 0
        for a, b in windows(r):
            matching = [p for p in turns if p[2] == a[5] and a[3] < p[0] and p[1] < b[6]]
            total.update(measure(a, b, matching, records[0]["count"], observed))
            seen += len(matching)
        require(seen == len(turns), "unmatched poll")
    return total


if __name__ == "__main__":
    if len(sys.argv) not in (1, 3):
        sys.exit("usage: worker.py [RAW_DIR OUT_DIR]")
    for name in ("results", "repeat"):
        args = anchors(name)
        if len(sys.argv) == 3:
            packet = export(Path(sys.argv[1]) / (name+"-raw.gz"), *args)
        else:
            with gzip.open(HERE / (name+".gz"), "rt") as f:
                packet = json.load(f)
        totals = replay(packet, *args)
        print(name, dict(totals))
        for field in ("connection", "socket", "queued_time", "fresh_time", "trailer_time"):
            print(field, *(f"{100*totals[field+k]/totals['cpu']:.2f}%" for k in ("_min", "_sensitive")))
        if len(sys.argv) == 3:
            with (Path(sys.argv[2]) / (name+".gz")).open("xb") as f:
                f.write(gzip.compress(json.dumps(packet, separators=(",", ":")).encode(), mtime=0))
