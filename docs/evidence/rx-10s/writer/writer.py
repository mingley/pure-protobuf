"""RX-10q follow-up. Distinguish preceding socket calls from bytes in one write."""
import argparse
from bisect import bisect_left, bisect_right
import gzip
import json
from pathlib import Path
from statistics import median
import sys

sys.path.insert(0, "docs/evidence/rx-10q")
import channel
from channel import old, pair, require

PRIOR = Path("docs/evidence/rx-10q")


def payloads(raw):
    """Identify the DATA payload bytes accepted by each successful syscall."""
    parts = pair.K["partition"](raw["calls"], raw["frames"], raw["bytes"])
    data, first = [], {}
    for index, pieces in enumerate(parts):
        data.append([])
        for j, offset, n in pieces:
            sid, _, kind, _ = raw["frames"][j]
            size = offset + n - max(9, offset)
            if kind == 0 and size > 0:
                first.setdefault(sid, index)
                data[-1].append([sid, size])
    return data, first


def extract(raw, ids, native):
    data, first = payloads(raw)
    calls = raw["calls"]
    ends = [c[1] for c in calls]
    starts = [p[14] for p in raw["polls"]]
    submitted = sorted((c[-1], c[0]) for c in raw["channel"])
    result = []
    for sid in ids:
        t = raw["channel"][sid // 2][-1]
        index = first[sid]
        end = calls[index][0]
        require(t <= end, "submission after first payload")
        writes = []
        for k in range(bisect_right(ends, t), index):
            a, b, _, _, sent = calls[k][:5]
            writes.append([a-t, b-t, sent, data[k]])
        later = [[other, q-t, first[other]-index] for q, other in
                 submitted[bisect_left(submitted, (t,)):bisect_left(submitted, (end,))]
                 if other != sid]
        spans = channel.between_polls(raw["polls"], starts, t, end, t) if native else None
        result.append([sid, writes, data[index], later, spans])
    return result


def export(path, archive, dest):
    prev = channel.load(archive)
    channel.validate(prev)
    with gzip.open(path, "rt") as f:
        cfg = old.line(f)
        require(all(prev[0][k] == cfg[k] for k in (*old.header(cfg), "cpus")), "changed header")
        rows = []
        for short in prev[1:-1]:
            job = short["job"]
            row = old.line(f)
            require(channel.compact(row, job, cfg["count"]) == short, "different RX-10q input")
            if job[3] == "trace":
                calls = extract(row["raw"], [t[0] for t in short["tail"]], job[2] == "native")
                rows.append(dict(job=job, calls=calls))
        require(prev[-1]["throttles"] == old.line(f)["end"]["nr_throttled"]
                - cfg["begin"]["nr_throttled"] and not f.read(), "footer")
    text = "".join(json.dumps(r, separators=(",", ":"))+"\n" for r in rows)
    with dest.open("xb") as f:
        f.write(gzip.compress(text.encode(), mtime=0))


def measure(c, values, n, native):
    """Times begin at first H2 DATA submission, even if HEADERS was not written yet."""
    sid, writes, here, later, spans = values
    wait = c["data_start"]-c["data_submit"]
    require(sid == c["sid"] and old.natural(sid), "wrong target stream")
    sizes = {}
    def stream(key):
        require(old.natural(key) and key % 2 and key < 2*n, "stream ID")

    def payload(parts):
        for key, size in parts:
            stream(key)
            sizes[key] = sizes.get(key, 0) + size
            require(old.natural(size) and 0 < size and sizes[key] <= 4*pair.MESSAGE, "payload bytes")
        return sum(size for _, size in parts)

    preceding = overlap = False
    previous = None
    for start, end, sent, parts in writes:
        require(type(start) is int and type(end) is int and start <= end and 0 < end <= wait
                and (previous is None or previous <= start), "prior socket order")
        require(type(sent) is int and sent >= -1 and payload(parts) <= max(0, sent)
                and sid not in sizes, "earlier payload")
        previous = end
        if start >= 0:
            preceding |= bool(parts)
        else:
            overlap |= bool(parts)
    payload(here)
    require(sid in sizes, "missing first payload")
    peers = set()
    for other, t, relative in later:
        stream(other)
        require(other != sid and other not in peers and old.natural(t) and t < wait
                and type(relative) is int and -len(writes) <= relative, "concurrent submission")
        peers.add(other)
        if relative < 0:
            require(t <= writes[relative][0] and any(key == other for key, _ in writes[relative][3]),
                    "inconsistent earlier write")
        else:
            require((relative == 0) == any(key == other for key, _ in here), "inconsistent shared write")
    require((native and isinstance(spans, list)) or (not native and spans is None), "native polls")
    previous = 0
    for end, start in spans or []:
        require(old.natural(end) and old.natural(start) and previous <= end <= start <= wait,
                "connection poll gaps")
        previous = start
    return dict(wait=wait, preceding=preceding, overlap=overlap, shared=any(k != sid for k, _ in here),
                crossed=bool(spans), later=bool(peers), passed=any(t > 0 and r < 0 for _, t, r in later),
                majority=2*wait > c["decoded"], post=2*(c["decoded"]-c["frame_end"]) > c["decoded"],
                service=2*(c["submitted"]-c["first"]) > c["decoded"])


def groups(prev, rows):
    channel.validate(prev)
    out = {}
    for r, q in zip(rows, (q for q in prev[1:-1] if q["job"][3] == "trace"), strict=True):
        _, depth, peer, _ = q["job"]
        require(r["job"] == q["job"], "launch")
        for tail, extra, events in zip(q["tail"], q["channel"], r["calls"], strict=True):
            c = dict(zip(old.COLUMNS, tail, strict=True))
            c["data_submit"] = extra[1][-1]
            item = measure(c, events, prev[0]["count"], peer == "native")
            key = (depth, peer, c["exhausted"] is not None, c["sid"] <= 15)
            out.setdefault(key, []).append(item)
    return out


def report(path, archive):
    data = groups(channel.load(archive), channel.load(path))
    print(path.name, "ns from submission to first payload write")
    for key, calls in sorted(data.items()):
        def typical(rows):
            times = [r["wait"] for r in rows]
            return median(times) if times else None
        print(*key[:2], "deferred" if key[2] else "-", "first8" if key[3] else "later",
              len(calls), typical(calls), "with/without preceding DATA",
              *(typical(r for r in calls if r["preceding"] == flag) for flag in (True, False)),
              *(f"{k}={sum(c[k] for c in calls)}" for k in calls[0] if k != "wait"))
    return data


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("raw", type=Path, nargs="?")
    p.add_argument("archive", type=Path, nargs="?")
    p.add_argument("output", type=Path, nargs="?")
    a = p.parse_args()
    if all(vars(a).values()):
        export(a.raw, a.archive, a.output)
        report(a.output, a.archive)
    elif not any(vars(a).values()):
        for file in ("results.gz", "repeat.gz"):
            report(Path(__file__).with_name(file), PRIOR/file)
    else:
        p.error("supply RAW.gz RX-10q.gz OUTPUT.gz or no arguments")
