"""Validate and combine the scheduled reports. Keep failures in all summaries."""
import gzip
import json
import sys
from pathlib import Path
from statistics import median
from peer import CASES, ORDERS

LABELS = ("before", "after", "tonic")
BUDGET_NS = 20_000_000


def read(path):
    if path.is_dir():
        for file in sorted(path.glob("*.json.gz")):
            yield json.loads(gzip.decompress(file.read_bytes()))
    else:
        with gzip.open(path) as stream:
            for line in stream:
                yield json.loads(line)


def main(path):
    groups = {}
    identity = None
    for record in read(path):
        spec = (record["identity"], record["client_cpus"], record["server_cpus"])
        identity = identity or spec
        assert spec == identity
        number = CASES.index(tuple(record["case"]))
        block, rows = record["block"], record["rows"]
        assert tuple(r["label"] for r in rows) == ORDERS[(block + number) % 6]
        assert (number, block) not in groups and block in range(6)
        n = record["case"][2]
        for r in rows:
            m = r["metrics"]
            assert (m["payload_pattern"], m["payload_request_bytes"], m["payload_response_bytes"]) == (
                "noise", n - 8, n - 4)
            assert m["payload_validation"] == "full-body" and m["warmup_successful_rpcs"] == 3
            assert m["successful_rpcs"] + m["failed_rpcs"] == m["completed_rpcs"]
            assert m["offered_rpcs"] == m["completed_rpcs"] + m["unstarted_rpcs"] + m["unfinished_rpcs"]
            assert m["offered_rpcs"] >= m["successful_rpcs"] > 0
            assert m["e2e_latency_nanos"]["p99_nanos"] >= m["e2e_latency_nanos"]["p50_nanos"] > 0
        groups[number, block] = {r["label"]: r for r in rows}
    assert len(groups) == 48
    print("""# Scheduled load by endpoint

Medians of six independent two-second windows per arm, including stalls.
Counts sum all six. A pass requires zero errors, every offer successful and
end-to-end p99 at most 20 ms. CPU covers both warmup and measurement and
is divided by verified message pairs. Peak is the server process high-water
mark, including startup. [Protocol and scope](README.md) · [All reports](peer.jsonl.gz)

| Varied side | Mode | Proto B | Arm | Offers | Success | Errors | Overflow | p50 ms | p99 ms | Worst p99 ms | Lag p99 ms | Client µs/pair | Server µs/pair | Peak KiB | Pass |
|---|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|""")
    comparisons = []
    for index, (side, shape, width, rate) in enumerate(CASES):
        name = "ping-pong" if shape == "bidi" else "pipeline"
        scores = {}
        for label in LABELS:
            runs = [groups[index, b][label] for b in range(6)]
            metrics = [row["metrics"] for row in runs]
            counts = [str(sum(m[key] for m in metrics)) for key in
                      ("offered_rpcs", "successful_rpcs", "failed_rpcs", "queue_overflows")]
            p50, p99 = ([m["e2e_latency_nanos"][k] / 1e6 for m in metrics]
                        for k in ("p50_nanos", "p99_nanos"))
            lag = median(m["scheduling_lag_nanos"]["p99"] for m in metrics) / 1e6
            cpu = {end: [row[end + "_cpu"] * 1e6 / (32 * m["successful_rpcs"])
                         for row, m in zip(runs, metrics)] for end in ("server", "client")}
            peak = median(r["server_peak_kib"] for r in runs)
            ok = sum(r["status"] == 0 and m["offered_rpcs"] == m["successful_rpcs"]
                     and m["e2e_latency_nanos"]["p99_nanos"] <= BUDGET_NS
                     for r, m in zip(runs, metrics))
            scores[label] = (p99, cpu[side])
            times = (median(p50), median(p99), max(p99), lag, median(cpu["client"]), median(cpu["server"]))
            cells = (side, name, str(width), label, *counts, *(f"{x:.3f}" for x in times),
                     f"{peak:.0f}", f"{ok}/6")
            print("|", " | ".join(cells), "|")
        comparisons.append((side, name, str(width), *(
            f"{sum(x < y for x, y in zip(scores['after'][k], scores[arm][k]))}/6"
            for arm in ("before", "tonic") for k in (0, 1))))
    print("""
Paired blocks with a lower value for the trial. A lower p99 alone can
coincide with dropped offers. Check completions and the budget above.

| Varied side | Mode | Proto B | p99 vs before | CPU vs before | p99 vs Tonic | CPU vs Tonic |
|---|---|---:|---:|---:|---:|---:|""")
    for row in comparisons:
        print("|", " | ".join(row), "|")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
