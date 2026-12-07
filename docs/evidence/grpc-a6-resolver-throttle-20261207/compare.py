#!/usr/bin/env python3
"""Compare the recorded per-process observations, paired by capture and block."""
import argparse
import csv
import itertools
from pathlib import Path
from statistics import median, quantiles


def ratio(pair, field):
    reference, candidate = pair
    return int(candidate[field]) / int(reference[field])


def median_or_nan(values):
    return median(values) if values else float("nan")


def report(rows, reference, candidate):
    key = lambda row: (row["workers"], row["mode"], row["state"])
    for cell, group in itertools.groupby(sorted(rows, key=key), key=key):
        blocks = {}
        for row in group:
            blocks.setdefault((row["capture"], int(row["block"])), {})[row["implementation"]] = row
        pairs = [(block[reference], block[candidate]) for _, block in sorted(blocks.items())
                 if reference in block and candidate in block]
        if not pairs:
            continue
        costs = [ratio(pair, "cpu_ns") for pair in pairs]
        quartiles = quantiles(costs, n=4, method="inclusive") if len(costs) > 1 else costs * 3
        clean = [ratio(pair, "cpu_ns") for pair in pairs
                 if all(int(row["throttle_periods"]) == 0 for row in pair)]
        half = len(costs) // 2
        print(*cell, "n", len(pairs), "cpu", f"{median(costs):.3f}",
              f"IQR[{quartiles[0]:.3f},{quartiles[2]:.3f}]",
              "halves", f"{median_or_nan(costs[:half]):.3f}/{median_or_nan(costs[half:]):.3f}",
              "wall", f"{median(ratio(pair, 'wall_ns') for pair in pairs):.3f}",
              "p99", f"{median(ratio(pair, 'p99_ns') for pair in pairs):.3f}",
              "wins", sum(cost < 1 for cost in costs),
              "clean", len(clean), f"{median_or_nan(clean):.3f}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate")
    parser.add_argument("reference")
    parser.add_argument("captures", nargs="+", type=Path)
    args = parser.parse_args()
    rows = []
    for capture in args.captures:
        with (capture / "raw.csv").open() as source:
            rows.extend(dict(row, capture=capture.name) for row in csv.DictReader(source))
    report(rows, args.reference, args.candidate)


if __name__ == "__main__":
    main()
