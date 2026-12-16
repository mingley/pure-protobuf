"""Check SX server calls and report the run with median throughput."""
import argparse
import itertools
import json
import math
from pathlib import Path

KEYS = ("cores", "transport", "load", "kind", "impl", "pass", "rep")
KINDS = ("unary", "stream")
LOADS = ("pingpong", "saturated")
TRANSPORTS = ("h2c", "tls")
PEERS = ("pbrs", "tonic")
ALL_PEERS = PEERS + ("cpp-cq", "cpp-callback", "go", "sx")
ALLOC = ("allocs_per_call", "alloc_bytes_per_call")


def read(lines):
    rows = {}
    for index, line in enumerate(lines, start=1):
        r = json.loads(line)
        if not isinstance(r, dict) or any(not isinstance(r.get(k), str) for k in KEYS):
            raise ValueError(f"invalid tags at line {index}")
        key = tuple(r[k] for k in KEYS)
        if key in rows or r["impl"] not in ALL_PEERS or "client" in r:
            raise ValueError(f"duplicate row or wrong server or client at line {index}")
        if (type(r.get("errors")) is not int or r["errors"] != 0 or
                type(r.get("calls")) is not int or r["calls"] <= 0):
            raise ValueError(f"failed or empty run {key}")
        metrics = ["calls_per_s", "seconds", "p50_us", "p99_us", "p999_us",
                   "server_cpu_us_per_call", "server_cpu_s", "loadgen_cpu_s", "server_hwm_kb"]
        if r["pass"] == "alloc":
            # Pooled SX servers can report zero mallocs and bytes in a full pass.
            if r["impl"] == "sx":
                if not all(type(r.get(m)) in (float, int) and math.isfinite(r[m]) and r[m] >= 0
                           for m in ALLOC):
                    raise ValueError(f"invalid allocation counters {key}")
            else:
                metrics.extend(ALLOC)
        elif r["pass"] != "time" or any(m in r for m in ALLOC):
            raise ValueError(f"unexpected instrumentation {key}")
        if not all(type(r.get(m)) in (float, int) and math.isfinite(r[m]) and r[m] > 0
                   for m in metrics):
            raise ValueError(f"invalid metrics {key}")
        if not r["p50_us"] <= r["p99_us"] <= r["p999_us"]:
            raise ValueError(f"invalid latency percentiles {key}")
        rows[key] = r
    if not rows:
        raise ValueError("no server results")
    return rows


def repeat_ratios(rows, cell, peers):
    return [rows[(*cell, "pbrs", "time", rep)]["calls_per_s"] /
            max(rows[(*cell, p, "time", rep)]["calls_per_s"] for p in peers[1:])
            for rep in ("1", "2", "3")]


def report(rows, cores, peers=PEERS):
    cells = list(itertools.product(cores, TRANSPORTS, LOADS, KINDS))
    passes = (("time", "1"), ("time", "2"), ("time", "3"), ("alloc", "1"))
    expected = {(*cell, peer, *when) for cell in cells for peer in peers for when in passes}
    if expected != rows.keys():
        raise ValueError(f"incomplete or unexpected rows, including {min(expected ^ rows.keys())}")
    for key, row in rows.items():
        depth = 1 if row["load"] == "pingpong" else 128
        if type(row.get("in_flight")) is not int or row["in_flight"] != depth:
            raise ValueError(f"wrong call depth {key}")
        seconds = 5 if row["pass"] == "time" else 3
        if abs(row["seconds"] - seconds) > 0.05:
            raise ValueError(f"unexpected measurement window {key}")
        # The raw h2 generator rounds elapsed seconds to ms and calls/s to integers.
        rate = row["calls_per_s"]
        if abs(row["calls"] - rate * row["seconds"]) > 0.0005 * rate + 0.5 * row["seconds"] + 0.001:
            raise ValueError(f"inconsistent rate {key}")
        if not math.isclose(row["server_cpu_s"] * 1e6 / row["calls"],
                            row["server_cpu_us_per_call"], abs_tol=0.00051):
            raise ValueError(f"inconsistent server CPU {key}")

    def median(cell, peer):
        runs = [rows[(*cell, peer, "time", rep)] for rep in ("1", "2", "3")]
        return sorted(runs, key=lambda r: r["calls_per_s"])[1]

    for cell in cells:
        pbrs = median(cell, "pbrs")
        best = max((median(cell, p) for p in peers[1:]), key=lambda r: r["calls_per_s"])
        wins = sum(r > 1 for r in repeat_ratios(rows, cell, peers))
        yield cell, pbrs, best, pbrs["calls_per_s"] / best["calls_per_s"], wins


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("path", type=Path)
    cli.add_argument("--cores", nargs="+", choices=["1", "4"], default=["1", "4"])
    mode = cli.add_mutually_exclusive_group()
    mode.add_argument("--check-rows", action="store_true", help="check samples in a partial run")
    mode.add_argument("--full", action="store_true", help="require all six servers for each selected core count")
    args = cli.parse_args()
    rows = read(args.path.read_text().splitlines())
    if args.check_rows:
        return
    peers = ALL_PEERS if args.full else PEERS
    results = list(report(rows, args.cores, peers))
    def pair(key, source):
        return " / ".join(f"{r[key]:,}" for r in source)

    label = "Best peer/s" if args.full else "Tonic/s"
    print(f"| Cores | Mode | Load | Operation | pbrs/s | {label} | Ratio | Repeat range | Wins | p99 µs |")
    print("| --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    for cell, native, best, rate, wins in results:
        ratios = repeat_ratios(rows, cell, peers)
        name = best["impl"] + " " if args.full else ""
        print(f"| {' | '.join(cell)} | {native['calls_per_s']:,} | {name}{best['calls_per_s']:,} "
              f"| {rate:.2f}× | {min(ratios):.2f}–{max(ratios):.2f}× | {wins}/3 "
              f"| {pair('p99_us', [native, best])} |")

    print()
    print("| Cores | Mode | Load | Operation | Server CPU µs | Allocations | Bytes | Peak RSS KiB |")
    print("| --- | --- | --- | --- | ---: | ---: | ---: | ---: |")
    for cell, native, best, _, _ in results:
        allocs = [rows[(*cell, p, "alloc", "1")] for p in ("pbrs", best["impl"])]
        print(f"| {' | '.join(cell)} | {pair('server_cpu_us_per_call', [native, best])} "
              f"| {pair('allocs_per_call', allocs)} | {pair('alloc_bytes_per_call', allocs)} "
              f"| {pair('server_hwm_kb', [native, best])} |")


if __name__ == "__main__":
    main()
