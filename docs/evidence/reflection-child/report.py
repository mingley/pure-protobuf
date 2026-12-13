"""Check alignment and emit the measurements, losses and per-case ratios."""
from collections import Counter
import csv
import gzip
import json
from pathlib import Path
from statistics import median
import sys

from timing import SIDES, orders

args = [a for a in sys.argv[1:] if a != "--csv"]
if len(args) > 1 or not __debug__:
    sys.exit("usage: python3 -B report.py [--csv] [MEASUREMENT_DIRECTORY]")
folder = Path(args[0]) if args else Path(__file__).resolve().parent
costs = {side: json.loads((folder / f"{side}.json").read_text()) for side in SIDES}
keys = list(costs["current"])
assert len(keys) == 156
assert Counter(k.split("/")[1] for k in keys) == dict(fresh=52, reuse=52, length=52)
assert all(list(rows) == keys for rows in costs.values())
for key in keys:
    expected = costs["current"][key.split("/")[0] + "/fresh"][0]
    for rows in costs.values():
        length, instructions, requests, nbytes = rows[key]
        assert length == expected and instructions > 0 and nbytes >= requests >= 0

runs = json.loads(gzip.decompress((folder / "samples.json.gz").read_bytes()))
assert len(runs) == 12
for run, order in zip(runs, orders(), strict=True):
    assert tuple(run) == order
    for rows in run.values():
        assert list(rows) == keys
        for key, (size, n, cpu, elapsed, p50, p99) in rows.items():
            assert size == costs["current"][key][0]
            expected = min(60_000, max(2000, 3_000_000 // (size + 32)))
            assert n == (1024 if key.startswith("depth-") else expected)
            assert min(cpu, elapsed) > 0 and 0 < p50 <= p99


def ratios(key, a, b, samples=runs):
    return [median(r[a][key][c] / r[b][key][c] for r in samples) for c in range(2, 6)]


def worst(key):
    blocks = [ratios(key, "peer", "sized", runs[i:i+4]) for i in (0, 4, 8)]
    return [min(column) for column in zip(*blocks, strict=True)]


def costs_over(key, a, b):
    return costs[a][key][1] / costs[b][key][1]


def guard(a, b):
    ir = [k for k in keys if costs_over(k, a, b) > 1.01]
    mem = [k for k in keys if any(costs[a][k][i] > costs[b][k][i] for i in (2, 3))]
    print(a, "vs", b, "instruction increases >1%", len(ir), *ir)
    print(a, "vs", b, "allocation or byte increases", len(mem), *mem)


if "--csv" in sys.argv:
    csvout = csv.writer(sys.stdout)
    metrics = ["cpu", "elapsed", "p50", "p99"]
    csvout.writerow(["key", "side", "wire_bytes", "Ir_per_op", "requests", "requested_bytes",
                     *[m + "_ns" for m in metrics], *[m + "_over_sized" for m in metrics],
                     *["min_block_peer_over_sized_" + m for m in metrics]])
    for key in keys:
        for side in SIDES:
            size, ir, calls, requested = costs[side][key]
            count = 16 if key.startswith("depth-") else 256
            times = [median(r[side][key][c] / (r[side][key][1] if c < 4 else 1) for r in runs)
                     for c in range(2, 6)]
            csvout.writerow([key, side, size, ir / count, calls, requested,
                             *times, *ratios(key, side, "sized"), *worst(key)])
else:
    guard("sized", "current")
    guard("direct", "sized")
    for operation in ("fresh", "reuse", "length"):
        relevant = [k for k in keys if k.endswith("/" + operation)]
        print(operation, ">=3x", sum(min(worst(k)) >= 3 for k in relevant), "/", len(relevant))
    for key in keys:
        if key.split("/")[0] in ("nested", "child-words", "depth-2", "depth-8", "depth-64",
                                "payload-128", "words-7", "control-2-2"):
            print(key, "direct/sized Ir", round(costs_over(key, "direct", "sized"), 3),
                  "peer/sized", *(round(x, 3) for x in ratios(key, "peer", "sized")),
                  "min", round(min(worst(key)), 3))
