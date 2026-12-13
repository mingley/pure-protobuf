"""Validate the archived rows. Pass --csv to inspect every case."""
from collections import Counter
import csv
import gzip
import json
from pathlib import Path
from statistics import median
import sys

from timing import orders

study = Path(__file__).resolve().parent
args = [a for a in sys.argv[1:] if a != "--csv"]
if len(args) > 1 or not __debug__:
    sys.exit("usage: python3 -B report.py [--csv] [MEASUREMENT_DIRECTORY]")
folder = Path(args[0]) if args else study
labels = ("old", "grouped", "current", "size", "emit", "peer")
costs = {name: json.loads((folder / f"{name}.json").read_text()) for name in labels}
keys = list(costs["current"])
assert len(keys) == 117
assert Counter(k.split("/")[1] for k in keys) == dict(fresh=39, reuse=39, length=39)
assert all(list(rows) == keys for rows in costs.values())
for key in keys:
    nbytes = costs["current"][key][0]
    case = key.split("/")[0]
    assert nbytes == costs["current"][case + "/fresh"][0]
    if case.startswith(("words-", "double-", "several-")):
        kind, count = case.split("-")
        widths = {"words": (4,), "double": (8,), "several": (4, 8)}[kind]
        payloads = [width * int(count) for width in widths]
        expected = sum(n + (2 if n < 128 else 3) for n in payloads)
        assert nbytes == expected + (22 if kind == "several" else 0)
    for label in labels:
        length, ir, calls, requested = costs[label][key]
        assert nbytes == length and ir > 0 and requested >= calls >= 0

stages = json.loads((folder / "stages.json").read_text())
assert set(stages) == set(labels[:-1]) | {"old-out", "grouped-out"}
for label, rows in stages.items():
    assert list(rows) == [k for k in keys if k.endswith("/reuse") and
                          k.startswith(("words", "double", "several", "control"))]
    for k, record in rows.items():
        expected = {"preflight", "emit", "other"}
        if label.endswith("-out"):
            expected.add("prefix")
        else:
            assert sum(record.values()) == costs[label][k][1]
        assert set(record) == expected and min(record.values()) > 0

samples = json.loads(gzip.decompress((folder / "samples.json.gz").read_bytes()))
runs = {0: [], 1: []}
for i, order in enumerate(orders()):
    for offset in range(2):
        debug, block = samples[2 * i + offset]
        assert debug == (i + offset + 1) % 2 and tuple(block) == order
        for rows in block.values():
            assert list(rows) == keys
            for k, (size, n, cpu, elapsed, p50, p99) in rows.items():
                assert size == costs["current"][k][0]
                assert n == min(60_000, max(2000, 3_000_000 // (size + 32)))
                assert min(cpu, elapsed) > 0 and 0 < p50 <= p99
        runs[debug].append(block)
assert len(samples) == 48 and len(runs[0]) == len(runs[1]) == 24


def ratio(rows, key, a="peer", b="current", column=2):
    # Identical wire sizes and iteration counts within each pair.
    return median(r[a][key][column] / r[b][key][column] for r in rows)


def minimum_ratio(key, column, peer="peer"):
    return min(ratio(rows[i:i+8], key, a=peer, column=column)
               for rows in runs.values() for i in (0, 8, 16))


def meets(key, columns, peers=("peer",)):
    return all(minimum_ratio(key, c, peer) >= 3 for c in columns for peer in peers)


if "--csv" in sys.argv:
    out = csv.writer(sys.stdout)
    out.writerow(["debug", "key", "implementation", "wire_bytes", "Ir_per_256", "requests",
                  "requested_bytes", "cpu_ns", "elapsed_ns", "p50_ns", "p99_ns",
                  "paired_cpu_over_current", "paired_elapsed_over_current",
                  "paired_p50_over_current", "paired_p99_over_current",
                  "min_block_cpu_over_current", "min_block_elapsed_over_current",
                  "min_block_p50_over_current", "min_block_p99_over_current"])
    for debug, rows in runs.items():
        for key in keys:
            for name in rows[0]:
                # Only the debug 1 binaries were profiled. Relink controls have timings only.
                counts = costs[name][key] if debug == 1 and name in costs else [rows[0][name][key][0], "", "", ""]
                measurements = [r[name][key] for r in rows]
                ns = [median(m[c] / m[1] if c < 4 else m[c] for m in measurements) for c in range(2, 6)]
                ratios = [ratio(rows, key, a=name, column=c) for c in range(2, 6)]
                minima = [min(ratio(rows[i:i+8], key, a=name, column=c)
                              for i in (0, 8, 16)) for c in range(2, 6)]
                out.writerow([debug, key, name, *counts, *(round(v, 5) for v in ns + ratios + minima)])
    sys.exit()

prior = study.parent / "reflection-sinks/vector"
for name, original in (("old", "base"), ("grouped", "trial"), ("peer", "peer")):
    previous = json.loads((prior / f"{original}.json").read_text())
    print(name, "previous exact cost matches", sum(costs[name][k] == v for k, v in previous.items()), "/", len(previous))
print("current/grouped identical costs", costs["current"] == costs["grouped"])
print("over 1% more instructions vs old",
      [k for k in keys if 100 * costs["current"][k][1] > 101 * costs["old"][k][1]])
print("allocation changes vs old", [k for k in keys if costs["current"][k][2:] != costs["old"][k][2:]])
for mode in ("fresh", "reuse", "length"):
    group = [k for k in keys if k.endswith("/" + mode)]
    print(mode, "3x CPU", sum(meets(k, [2]) for k in group), "3x all four", sum(meets(k, range(2, 6)) for k in group), "/", len(group))
    print("misses", [k for k in group if not meets(k, range(2, 6))])
    print("sensitive to peer link", [k for k in group if meets(k, range(2, 6))
                                     and not meets(k, range(2, 6), ("peer-old", "peer-grouped"))])
for name, rows in stages.items():
    print(name, "several/reuse instructions", {k: round(v / 256, 2) for k, v in rows["several/reuse"].items()})
for debug, rows in runs.items():
    print("debug", debug, "CPU ratios old/grouped old/size old/emit old/current peer/current peer-old/peer peer-grouped/peer")
    for key in keys:
        if key.endswith("/reuse") or key in ("several/length", "several/fresh", "expanded/fresh"):
            pairs = (("old", "grouped"), ("old", "size"), ("old", "emit"), ("old", "current"),
                     ("peer", "current"), ("peer-old", "peer"), ("peer-grouped", "peer"))
            print(key, *(f"{ratio(rows, key, a, b):.3f}" for a, b in pairs))
