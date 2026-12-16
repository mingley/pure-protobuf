"""Bound first-reply queue delivery from the serialized RX-10t client reader."""
from collections import defaultdict
import gzip
from hashlib import sha256
import json
from pathlib import Path
from statistics import median
import sys

PREVIOUS = Path("docs/evidence/rx-10t/reader")
sys.path.insert(0, str(PREVIOUS))
import reader
from reader import channel, old, require

HERE = Path(__file__).resolve().parent


def witnesses(row, compact):
    """Keep adjacent positive reads. A failed read advances neither byte cursor."""
    reads, clients = row["reads"], row["raw"]["clients"]
    boundaries = reader.pair.boundaries(reads, len(clients))
    calls = reads["calls"]
    following = {}
    last = None
    for i, call in enumerate(calls):
        if call[4] > 0:
            if last is not None:
                following[last] = i
            last = i
    pairs = []
    for sid, *_ in compact["tail"]:
        start = clients[sid // 2][1]

        def stamp(index):
            begin, end, offset, _, size, *_ = calls[index]
            return [begin - start, end - start, offset, size]

        first = boundaries[sid][3]
        pairs.append([sid, stamp(first), stamp(following[first]) if first in following else None])
    return pairs


def project(raw_path, previous):
    """Rerun RX-10t on every raw launch and require exact agreement."""
    rows = channel.load(previous)
    reader.validate(rows)
    evidence = []
    with gzip.open(raw_path, "rt") as src:
        cfg = old.line(src)
        require(dict(old.header(cfg), cpus=cfg["cpus"], client_probe=cfg["client_probe"],
                     offsets_ns=old.COLUMNS, latency_ns=old.METRICS, events_ns=channel.EVENTS,
                     reads_ns=reader.READS) == rows[0], "wrong capture header")
        for expected in rows[1:-1]:
            row = old.line(src)
            job = expected["job"]
            actual = reader.compact(row, job, cfg["count"])
            require(actual == expected, "raw and retained launches differ")
            if actual["joined"]:
                evidence.append([job, witnesses(row, actual)])
        require(old.line(src)["end"]["nr_throttled"] - cfg["begin"]["nr_throttled"]
                == rows[-1]["throttles"] and not src.read(), "bad footer")
    return {"source": sha256(previous.read_bytes()).hexdigest(), "traces": evidence}


def valid_read(stamp):
    return isinstance(stamp, list) and len(stamp) == 4 and all(map(old.natural, stamp)) and (
        stamp[0] <= stamp[1] and stamp[3] > 0)


def bounds(c, witness):
    """Return conservative time remaining after queue delivery and after a later RPC."""
    sid, read, successor = witness
    end, decoded = c["frame_read"], c["decoded"]
    require(old.natural(sid) and sid == c["sid"] and valid_read(read)
            and read[:2] == [c["frame_begin"], end], "wrong stream or completing read")
    if successor is None:
        require(end == c["trailers_read"], "missing later read")
        upper = decoded
    else:
        require(valid_read(successor) and successor[0] >= end
                and successor[2] == read[2] + read[3], "read ordering or byte gap")
        if end < c["trailers_read"]:
            require(successor[1] <= c["trailers_read"], "skipped trailer read")
        upper = min(successor[0], decoded)
    # A different call started after this read cannot decode its own
    # response before the serial reader has processed the earlier DATA.
    other = min((done for _, start, done in c["peers"] if start > end), default=decoded)
    require(upper <= other, "new RPC decoded before next socket read")
    return decoded, decoded - end, decoded - upper, decoded - other


def validate(previous, evidence):
    rows = channel.load(previous)
    reader.validate(rows)
    require(evidence["source"] == sha256(previous.read_bytes()).hexdigest(), "wrong source")
    groups = defaultdict(list)
    traces = (row for row in rows[1:-1] if row["joined"])
    for row, (job, pairs) in zip(traces, evidence["traces"], strict=True):
        require(job == row["job"], "wrong launch")
        for tail, reads, progress, pair in zip(row["tail"], row["reads"], row["peers"], pairs, strict=True):
            c = dict(zip(old.COLUMNS, tail, strict=True))
            c.update(zip(reader.READS, reads, strict=True))
            c["peers"] = progress[1]
            key = job[2], c["exhausted"] is not None, c["sid"] <= 15
            groups[key].append(bounds(c, pair))
    return groups


def summarize(values):
    late = [(total, after_read, after_queue, after_peer)
            for total, after_read, after_queue, after_peer in values if 2 * after_read > total]
    counts = [len(values), len(late), sum(2*q > t for t, _, q, _ in late),
              sum(2*p > t for t, _, _, p in late)]
    if not late:
        return counts
    return counts + [round(median(x), 2) for x in (
        [100*q/t for t, _, q, _ in late], [100*q/r for _, r, q, _ in late],
        [(r-q)/1000 for _, r, q, _ in late], [q/1000 for _, _, q, _ in late])]


def report(previous, path):
    for key, values in sorted(validate(previous, json.loads(path.read_text())).items()):
        print(*key, *summarize(values))


if __name__ == "__main__":
    if len(sys.argv) == 1:
        for name in ("results", "repeat"):
            print(name, "server deferred first8 total late queue peer %first %postread gap_us remaining_us")
            report(PREVIOUS / (name + ".gz"), HERE / (name + ".json"))
    elif len(sys.argv) == 4:
        raw, previous, dest = map(Path, sys.argv[1:])
        data = project(raw, previous)
        validate(previous, data)
        with dest.open("x") as out:
            print(json.dumps(data, separators=(",", ":")), file=out)
        report(previous, dest)
    else:
        sys.exit("usage: delivery.py [RAW.gz RX10T.gz OUTPUT.json]")
