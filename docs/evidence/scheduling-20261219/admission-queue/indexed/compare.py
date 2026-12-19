"""Audit all calls before comparing throughput, latency and CPU by matched block."""
from collections import defaultdict
import csv
import gzip
import json
from pathlib import Path
from statistics import median
import sys

from load import CASES, DURATION, ORDERS, PEERS


def read(folder):
    for block in range(len(ORDERS)):
        for case in CASES:
            path = folder / f"{block}-{case[0]}.json.gz"
            with gzip.open(path) as file:
                yield json.load(file)


def summarize(row, rate):
    m = row["metrics"]
    offered = m["offered_rpcs"]
    dispatched = m["dispatched_rpcs"]
    done = m["completed_rpcs"]
    ok = m["successful_rpcs"]
    assert offered == dispatched + m["unstarted_rpcs"]
    assert dispatched == m["attempted_rpcs"] == done + m["unfinished_rpcs"]
    assert done == ok + m["failed_rpcs"]
    assert m["status_errors"].get("QUEUE_OVERFLOW", 0) == m["queue_overflows"]
    assert m["duration_nanos"] >= DURATION * 1_000_000_000
    assert m["first_response_samples"] <= done
    assert m["unfinished_rpcs"] == m["timeouts"] == 0
    assert m["queue_overflows"] == m["unstarted_rpcs"]
    assert sum(m["status_errors"].values()) == m["queue_overflows"] + m["failed_rpcs"]
    assert 0 < ok <= done
    assert m["warmup_successful_rpcs"] == 3
    assert m["payload_response_bytes"] == 64 and m["payload_request_bytes"] == 0
    # load.rs starts at offset zero and advances by the rounded whole-ns
    # period until offset >= duration. E.g. 6500/s gives 13001 offers.
    period = (1_000_000_000 + rate // 2) // rate if rate else 1
    due = (DURATION * 1_000_000_000 + period - 1) // period
    missing = due - offered if rate else 0
    if missing:
        assert m["first_unoffered_ns"] == offered * period
    assert missing >= 0
    assert row["status"] == int(bool(missing or m["status_errors"]))
    complete = (not missing and ok == offered and row["status"] == 0
                and m["first_response_samples"] == ok and not m["status_errors"]
                and not m["timeouts"] and not m["failed_rpcs"])
    lag = m.get("scheduling_lag_nanos") or {}
    first, end = m["first_response_latency_nanos"], m["e2e_latency_nanos"]
    valid = complete and (not rate or lag["max"] * 10 <= end["p50_nanos"])
    return dict(offered=offered, missed=missing, overflow=m["queue_overflows"],
                unstarted=m["unstarted_rpcs"], unfinished=m["unfinished_rpcs"],
                failed=m["failed_rpcs"], timeouts=m["timeouts"], success=ok,
                first_samples=m["first_response_samples"], exit_code=row["status"],
                complete=int(complete), valid=int(valid), qps=ok*1e9/m["duration_nanos"],
                cpu_us=row["client_cpu"]*1e6/ok,
                first50=first["p50_nanos"]/1e6 if valid else None,
                first99=first["p99_nanos"]/1e6 if valid else None,
                end50=end["p50_nanos"]/1e6 if valid else None,
                end99=end["p99_nanos"]/1e6 if valid else None,
                lag50=lag.get("p50", 0)/1e6, lag99=lag.get("p99", 0)/1e6,
                lag_max=lag.get("max", 0)/1e6)


def compare(records, out):
    groups = defaultdict(dict)
    identity = None
    rows = []
    for record in records:
        identity = identity or record["identity"]
        assert identity == record["identity"]
        block, case = record["block"], tuple(record["case"])
        assert case in CASES and block in range(len(ORDERS))
        order = ORDERS[(block + CASES.index(case)) % len(ORDERS)]
        assert tuple(r["label"] for r in record["rows"]) == order
        for position, r in enumerate(record["rows"]):
            who = r["label"]
            stats = summarize(r, case[3])
            group = groups[case[0], who]
            assert block not in group
            group[block] = stats
            rows.append(dict(case=case[0], block=block, order=position, client=who, **stats))
    assert len(rows) == len(CASES) * len(ORDERS) * len(PEERS)
    with (out / "calls.csv").open("w", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=rows[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    print("# Streaming against a fixed Tonic server\n")
    print("All runs, including failures. Latencies are ms. CPU is µs per successful call. "
          "Counts are sums. Rates, CPU and quantiles are medians of six runs. "
          "Peak lag is the worst lag in any run. We report latency only when all six runs passed. "
          "Scheduled runs must complete every call and keep maximum lag at or below 10% of median completion time.\n")
    print("| Load | Client | Complete | Valid | Success | Rejected | Failed | Missing | Calls/s | CPU | First p50 | "
          "First p99 | End p50 | End p99 | Lag p50 | Lag p99 | Peak lag |")
    print("| --- | --- |" + " ---: |" * 15)
    for name, _, _, rate in CASES:
        for who in PEERS:
            g = list(groups[name, who].values())
            def total(k):
                return sum(r[k] for r in g)
            def mid(k):
                return median(r[k] for r in g)
            latencies = "– | – | – | –"
            if total("valid") == len(g):
                latencies = " | ".join(f"{mid(k):.3f}" for k in ("first50", "first99", "end50", "end99"))
            lags = "– | – | –"
            if rate:
                lags = f"{mid('lag50'):.3f} | {mid('lag99'):.3f} | {max(r['lag_max'] for r in g):.3f}"
            print(f"| {name} | {who} | {total('complete')}/6 | {total('valid')}/6 | {total('success'):,} | "
                  f"{total('overflow'):,} | {total('failed'):,} | {total('missed'):,} | {mid('qps'):,.0f} | "
                  f"{mid('cpu_us'):.2f} | {latencies} | {lags} |")
    print("\n## Valid pairs\n")
    print("Median paired ratios and wins. Above one favors indexed. "
          "Calls/s uses indexed divided by peer. Costs use peer divided by indexed. "
          "Each cell counts wins over the matched peer.\n")
    print("| Load | Peer | Pairs | Calls/s | CPU | First p50 | First p99 | End p50 | End p99 |")
    print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for name, *_ in CASES:
        for who in ("before", "tonic"):
            pairs = [(groups[name, "indexed"][b], groups[name, who][b]) for b in range(len(ORDERS))]
            valid = [(a, b) for a, b in pairs if a["valid"] and b["valid"]]
            values = []
            for key in ("qps", "cpu_us", "first50", "first99", "end50", "end99"):
                ratios = [(a[key]/b[key] if key == "qps" else b[key]/a[key]) for a, b in valid]
                values.append(f"{median(ratios):.3f}× ({sum(x > 1 for x in ratios)})" if valid else "–")
            print(f"| {name} | {who} | {len(valid)}/6 | " + " | ".join(values) + " |")


if __name__ == "__main__":
    data = Path(sys.argv[1])
    out = Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    if data.is_dir():
        records = list(read(data))
        with gzip.open(out / "reports.jsonl.gz", "xt") as stream:
            for r in records:
                print(json.dumps(r, separators=(",", ":")), file=stream)
    else:
        with gzip.open(data) as stream:
            records = [json.loads(line) for line in stream]
    compare(records, out)
