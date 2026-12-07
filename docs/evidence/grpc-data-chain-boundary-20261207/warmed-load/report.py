#!/usr/bin/env python3
"""Summarize each offered population and compare complete matched N/2N cells."""
import argparse
from collections import defaultdict
import gzip
import json
from pathlib import Path

from screen import BAD, GOOD, HASHES, schedule


def check_cell(row):
    counts = row["counts"]
    offered = row["spec"][3]
    successes = counts["successful_rpcs"]
    rejected = counts["queue_overflows"]
    assert counts["offered_rpcs"] == offered == successes + rejected
    assert all(counts[key] == successes for key in GOOD if key != "offered_rpcs")
    assert all(counts[key] == 0 for key in BAD if key not in ("queue_overflows", "unstarted_rpcs"))
    assert counts["unstarted_rpcs"] == rejected
    assert counts["status_errors"] == ({"QUEUE_OVERFLOW": rejected} if rejected else {})
    assert row["ok"] == (rejected == 0)
    assert row["exit"] == (1 if rejected else 0)


def report(path, mode, rate, digests):
    data = json.loads(gzip.decompress(path.read_bytes()))
    assert data.get("rate", 2048) == rate and data["mode"] == mode
    assert data["binaries"] == digests
    rows = data["cells"]
    assert [tuple(row["spec"]) for row in rows] == list(schedule(mode, rate))
    sums = {key: sum(row["counts"][key] for row in rows) for key in GOOD + BAD}
    print(rate, mode, "cells", len(rows), "offered", sums["offered_rpcs"], "completed",
          sums["successful_rpcs"], "rejected", sums["queue_overflows"], "clean",
          sum(row["ok"] for row in rows))
    if mode == "timing":
        print("cgroup throttled µs", sum(row["throttle_us"] for row in rows))
    groups = defaultdict(dict)
    for row in rows:
        check_cell(row)
        block, role, size, offered = row["spec"]
        groups[role, size, block][offered] = row
        assert row["warmup"] == (8 if mode == "wire" else 32)
        if not row["ok"]:
            print("rejected cell", row["spec"], row["counts"]["queue_overflows"])
        if mode == "wire" and row["ok"]:
            wire = row["wire"]
            assert wire["calls"] == offered + row["warmup"] and wire["accepted_connections"] == 1
            print(role, size, "own trailer + DATA", wire["own_trailer_shared"], "/", wire["calls"],
                  "writes", wire["writes"], "DATA frame sizes", wire["payload_lengths"])
        if mode == "counts":
            assert row["producer"]["sends"] == (row["warmup"] + row["counts"]["successful_rpcs"]) * 4
    if mode == "wire":
        return
    for (role, size, block), group in sorted(groups.items()):
        first, second = sorted(group)
        low, high = group[first], group[second]
        if mode == "timing":
            p99 = {key: round(pair[1] / 1000, 2) for key, pair in high["latency_ns"].items()}
            print("2N", block, role, size, high["counts"]["successful_rpcs"], "/", second, "p99 µs", p99)
        if low["ok"] and high["ok"]:
            if mode == "counts":
                slope = {key: round((high["server_alloc"][key] - low["server_alloc"][key]) / (second-first), 2)
                         for key in low["server_alloc"]}
                print("N/2N", block, role, size, "server allocator/RPC", slope)
            else:
                slope = {endpoint: round((high[endpoint+"_cpu_ns"] - low[endpoint+"_cpu_ns"]) /
                                         (second-first) / 1000, 2) for endpoint in ("server", "client")}
                print("N/2N", block, role, size, "CPU µs/RPC", slope)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--results", type=Path, default=Path(__file__).resolve().parent)
    parser.add_argument("--rebuilt", action="store_true", help="Allow hashes from a local rebuild")
    args = parser.parse_args()
    digests = HASHES
    if args.rebuilt:
        digests = json.loads(gzip.decompress((args.results/"timing.json.gz").read_bytes()))["binaries"]
    print("endpoint SHA-256", digests)
    for rate, prefix in [(2048, ""), (256, "low-")]:
        for mode in ("wire", "timing", "counts"):
            report(args.results / f"{prefix}{mode}.json.gz", mode, rate, digests)


if __name__ == "__main__":
    main()
