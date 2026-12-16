"""Verify the RX-10f cells, reproduce paired sensitivity checks, and audit frame excerpts."""
import gzip
import hashlib
import json
from pathlib import Path
from runpy import run_path
from statistics import mean, median
import sys

HERE = Path(__file__).resolve().parent
capture = run_path(str(HERE / "delivery.py"))
require = capture["require"]


def audit_excerpt(events):
    for stream, req, resp in events["excerpt"]:
        # Event = [monotonic raw nanoseconds, IO number, driver thread, type, flags, bytes].
        require(tuple(req[0][3:5]) == (1, 4) and tuple(req[-1][3:5]) == (0, 1) and
                sum(r[5] for r in req if r[3] == 0) == 1055, "request framing")
        require(tuple(resp[0][3:5]) == (1, 4) and tuple(resp[-1][3:5]) == (1, 5) and
                all(tuple(r[3:5]) == (0, 0) for r in resp[1:-1]) and
                sum(r[5] for r in resp[1:-1]) == 4140, "response framing")
        remaining = 1035
        for data in resp[1:-1]:
            remaining -= data[5]
            if remaining <= 0:
                break
        received, header = req[-1], resp[0]
        require(events["calls"][stream // 2] == [
            header[0] - received[0], data[0] - header[0], data[1] - header[1],
            int(data[2] != header[2]), int(received[2] != header[2]), len(resp) - 2,
        ], "event/call mismatch")


def summarize(events):
    pairs = [(h, d) for h, d, *_ in events["calls"]]
    pairs.sort(key=sum, reverse=True)
    slow = pairs[:(len(pairs) + 99) // 100]
    h, d, writes, changed, moved, frames = zip(*events["calls"])
    def p99(x):
        return sorted(x)[(99 * len(x) - 1) // 100] / 1000
    return dict(
        read_to_header=p99(h), header_to_first=p99(d), read_to_first=p99([sum(p) for p in pairs]),
        slow_before=mean(x for x, _ in slow) / 1000, slow_after=mean(y for _, y in slow) / 1000,
        split_pct=100 * sum(x > 0 for x in writes) / len(pairs),
        thread_before_pct=100 * mean(moved), thread_after_pct=100 * mean(changed),
        writes_per_call=events["writes"] / len(pairs), frames_per_call=mean(frames),
    )


def verify(path):
    data = json.loads(gzip.decompress(path.read_bytes()))
    ref = json.loads((capture["SB"] / "plaintext/timing.json").read_text())
    require(data["source"] == ref["source"] and data["workers"] == 2, "source or workers")
    require(data["observer_src_sha256"] == hashlib.sha256((HERE / "socket.c").read_bytes()).hexdigest(),
            "observer source changed")
    count = data["count"]
    require(count == (128 if data["pilot"] else 8192), "count")
    if path.resolve() == (HERE / "results.json.gz").resolve():
        require(not data["pilot"] and data["binary_sha256"] == ref["binary_sha256"] and
                data["cpus"] == [0, 1, 2, 3], "retained run identity")
    print(data["source"]["commit"], data["binary_sha256"], data["cpus"], len(data["rows"]) * count,
          "RPCs,", data["end"]["nr_throttled"] - data["start"]["nr_throttled"], "throttles")
    rows = {}
    for row, job in zip(data["rows"], capture["jobs"](data["pilot"]), strict=True):
        capture["check"](row, job, count)
        metric = row["metrics"]
        values = dict(first=metric["first_response_latency_nanos"]["p99_nanos"] / 1000,
                      end=metric["e2e_latency_nanos"]["p99_nanos"] / 1000,
                      rate=metric["throughput_qps"])
        if job[-1]:
            audit_excerpt(row["events"])
            values.update(summarize(row["events"]))
        rows[job] = values
    return rows


def report(rows):
    blocks = sorted({k[0] for k in rows})
    print("Depth / peer / socket observer, block medians. Times in microseconds")
    for depth in (8, 1):
        for peer in ("native", "tonic"):
            for observe in (False, True):
                series = [rows[i, depth, peer, observe] for i in blocks]
                print(depth, peer, observe,
                      *(f"{k}={median(r[k] for r in series):.2f}" for k in series[0]))
            for key in ("first", "end", "rate"):
                print("  observer shift %", key, *(
                    round((rows[i, depth, peer, True][key] / rows[i, depth, peer, False][key] - 1) * 100, 1)
                    for i in blocks))
        for on in (False, True):
            print("Native minus Tonic by block, observer", on)
            for key in ("first", "end", "read_to_header", "header_to_first", "read_to_first"):
                if key in rows[0, depth, "native", on]:
                    print(" ", key, *(round(rows[i, depth, "native", on][key] -
                                            rows[i, depth, "tonic", on][key], 1) for i in blocks))


if __name__ == "__main__":
    report(verify(Path(sys.argv[1]) if len(sys.argv) > 1 else HERE / "results.json.gz"))
