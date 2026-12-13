"""Validate both release builds. Print paired ratios or emit one CSV row per case and side."""
from collections import Counter
import csv
import gzip
import json
from pathlib import Path
from statistics import median
import sys

from timing import orders, SIDES

args = [a for a in sys.argv[1:] if a != "--csv"]
if len(args) > 1 or not __debug__:
    sys.exit("usage: python3 -B report.py [--csv] [MEASUREMENT_DIRECTORY]")
folder = Path(args[0]) if args else Path(__file__).resolve().parent
base, fixed = "current", "nested"
costs = {label: json.loads((folder / f"{label}.json").read_text()) for label in SIDES}
keys = list(costs[base])
assert len(keys) == 156
assert Counter(k.split("/")[1] for k in keys) == dict(fresh=52, reuse=52, length=52)
assert all(list(rows) == keys for rows in costs.values())
for key in keys:
    expected = costs[base][key.split("/")[0] + "/fresh"][0]
    for rows in costs.values():
        size, ir, calls, requested = rows[key]
        assert size == expected and ir > 0 and requested >= calls >= 0

samples = {}
for debug in (1, 0):
    runs = json.loads(gzip.decompress((folder / f"samples-{debug}.json.gz").read_bytes()))
    for run, order in zip(runs, orders(), strict=True):
        assert tuple(run) == order
        for rows in run.values():
            assert list(rows) == keys
            for k, (size, n, cpu, elapsed, p50, p99) in rows.items():
                assert size == costs[base][k][0]
                expected = min(60_000, max(2000, 3_000_000 // (size + 32)))
                assert n == (1024 if k.startswith("depth-") else expected)
                assert min(cpu, elapsed) > 0 and 0 < p50 <= p99
    samples[debug] = runs


def ratios(runs, k, side, denominator=fixed):
    return [median(row[side][k][i] / row[denominator][k][i] for row in runs) for i in range(2, 6)]


def minimum(k, denominator=fixed):
    return min(min(ratios(rows[i:i+4], k, "peer", denominator))
               for rows in samples.values() for i in (0, 4, 8))


def ir_change(k):
    return 100 * (costs[fixed][k][1] / costs[base][k][1] - 1)


if "--csv" in sys.argv:
    writer = csv.writer(sys.stdout)
    metrics = ["cpu", "elapsed", "p50", "p99"]
    writer.writerow(["debug", "case", "side", "wire_bytes", "Ir_per_op", "calls", "requested",
                     *[m + "_ns" for m in metrics], *[m + "_over_fixed" for m in metrics],
                     "worst_peer_over_fixed_across_builds_blocks_and_metrics"])
    for k in keys:
        worst = minimum(k)
        for debug, rows in samples.items():
            for side in SIDES:
                size, ir, calls, requested = costs[side][k]
                times = [median(row[side][k][i] / (row[side][k][1] if i < 4 else 1)
                                for row in rows) for i in range(2, 6)]
                batch = 16 if k.startswith("depth-") else 256
                counts = [ir / batch, calls, requested] if debug else [""] * 3
                writer.writerow([debug, k, side, size, *counts, *times, *ratios(rows, k, side), worst])
else:
    print("Ir increases over 1%", [k for k in keys if ir_change(k) > 1])
    print("More requests or bytes", [k for k in keys if any(
        costs[fixed][k][i] > costs[base][k][i] for i in (2, 3))])
    print("Peak Ir change", max((ir_change(k), k) for k in keys))
    for operation in ("fresh", "reuse", "length"):
        selected = [k for k in keys if k.endswith("/" + operation)]
        before = {k for k in selected if minimum(k, base) >= 3}
        after = {k for k in selected if minimum(k) >= 3}
        print(operation, "3x in all blocks (before, after, total)", len(before), len(after), len(selected))
        print("Added", sorted(after - before), "lost", sorted(before - after))
    for debug, rows in samples.items():
        print("debug", debug, "baseline/fixed CPU under 0.95",
              [k for k in keys if ratios(rows, k, base)[0] < 0.95])
        print("debug", debug, "peer/fixed CPU under one",
              [k for k in keys if ratios(rows, k, "peer")[0] < 1])
    for k in ("nested/reuse", "child-words/reuse", "depth-64/reuse", "payload-16384/reuse",
              "expanded/length", "words-7/reuse", "control-2-2/reuse"):
        print(k, f"Ir {ir_change(k):+.2f}%", "CPU ratios by build (baseline, control, peer)",
              *(round(ratios(rows, k, label)[0], 3)
                for rows in samples.values() for label in (base, "access", "peer")))
