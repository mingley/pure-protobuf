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


def read(lines):
    rows = {}
    for index, line in enumerate(lines, start=1):
        r = json.loads(line)
        key = tuple(r[k] for k in KEYS)
        if key in rows or r.get("client", "loadgen") != "loadgen":
            raise ValueError(f"duplicate row or wrong client at line {index}")
        if r["errors"] != 0 or type(r["calls"]) is not int or r["calls"] <= 0:
            raise ValueError(f"failed or empty run {key}")
        metrics = ["calls_per_s", "seconds", "p50_us", "p99_us", "p999_us",
                   "server_cpu_us_per_call", "server_cpu_s", "loadgen_cpu_s", "server_hwm_kb"]
        if r["pass"] == "alloc":
            metrics += ["allocs_per_call", "alloc_bytes_per_call"]
        if not all(type(r[m]) in (float, int) and math.isfinite(r[m]) and r[m] > 0
                   for m in metrics):
            raise ValueError(f"invalid metrics {key}")
        if not r["p50_us"] <= r["p99_us"] <= r["p999_us"]:
            raise ValueError(f"invalid latency percentiles {key}")
        rows[key] = r
    if not rows:
        raise ValueError("no server results")
    return rows


def report(rows, cores):
    cells = list(itertools.product(cores, TRANSPORTS, LOADS, KINDS))
    passes = (("time", "1"), ("time", "2"), ("time", "3"), ("alloc", "1"))
    expected = {(*cell, peer, *when) for cell in cells for peer in PEERS for when in passes}
    if expected != rows.keys():
        raise ValueError(f"incomplete or unexpected rows, including {min(expected ^ rows.keys())}")
    for key, row in rows.items():
        if row["in_flight"] != (1 if row["load"] == "pingpong" else 128):
            raise ValueError(f"wrong call depth {key}")
        seconds = 5 if row["pass"] == "time" else 3
        if abs(row["seconds"] - seconds) > 0.05:
            raise ValueError(f"unexpected measurement window {key}")

    def median(cell, peer):
        runs = [rows[(*cell, peer, "time", rep)] for rep in ("1", "2", "3")]
        return sorted(runs, key=lambda r: r["calls_per_s"])[1]

    for cell in cells:
        pbrs, tonic = (median(cell, peer) for peer in PEERS)
        rate = pbrs["calls_per_s"] / tonic["calls_per_s"]
        wins = sum(rows[(*cell, "pbrs", "time", rep)]["calls_per_s"] >
                   rows[(*cell, "tonic", "time", rep)]["calls_per_s"] for rep in ("1", "2", "3"))
        yield cell, pbrs, tonic, rate, wins


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("path", type=Path)
    cli.add_argument("--cores", nargs="+", choices=["1", "4"], default=["1", "4"])
    cli.add_argument("--check-rows", action="store_true", help="check samples in a partial run")
    args = cli.parse_args()
    rows = read(args.path.read_text().splitlines())
    if args.check_rows:
        return
    results = list(report(rows, args.cores))
    def pair(key, source):
        return " / ".join(f"{r[key]:,}" for r in source)

    print("| Cores | Mode | Load | Operation | pbrs/s | Tonic/s | Ratio | Repeat range | Wins | p99 µs |")
    print("| --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    for cell, native, tonic, rate, wins in results:
        ratios = [rows[(*cell, "pbrs", "time", rep)]["calls_per_s"] /
                  rows[(*cell, "tonic", "time", rep)]["calls_per_s"] for rep in ("1", "2", "3")]
        print(f"| {' | '.join(cell)} | {native['calls_per_s']:,} | {tonic['calls_per_s']:,} "
              f"| {rate:.2f}× | {min(ratios):.2f}–{max(ratios):.2f}× | {wins}/3 "
              f"| {pair('p99_us', [native, tonic])} |")

    print()
    print("| Cores | Mode | Load | Operation | Server CPU µs | Allocations | Bytes | Peak RSS KiB |")
    print("| --- | --- | --- | --- | ---: | ---: | ---: | ---: |")
    for cell, native, tonic, _, _ in results:
        allocs = [rows[(*cell, p, "alloc", "1")] for p in PEERS]
        print(f"| {' | '.join(cell)} | {pair('server_cpu_us_per_call', [native, tonic])} "
              f"| {pair('allocs_per_call', allocs)} | {pair('alloc_bytes_per_call', allocs)} "
              f"| {pair('server_hwm_kb', [native, tonic])} |")


if __name__ == "__main__":
    main()
