"""Inspect the initial PK-18o variants or print one patch against the baseline."""
import gzip
import json
from pathlib import Path
from statistics import median
import sys

here = Path(__file__).resolve().parent
data = json.loads(gzip.decompress((here / "trials.json.gz").read_bytes()))
trials = data["trials"]
if len(sys.argv) == 2 and sys.argv[1] in trials:
    print(trials[sys.argv[1]]["patch"], end="")
    sys.exit()
if not __debug__ or len(sys.argv) != 1:
    sys.exit("usage: python3 -B trials.py [" + " | ".join(trials) + "]")

before = json.loads((here / "current.json").read_text())
targets = ("words-9/length", "double-9/length")
assert trials["complete"]["costs"] == json.loads((here / "checked.json").read_text())
for name, trial in trials.items():
    costs = trial["costs"]
    assert list(costs) == list(before)
    for key, (size, ir, calls, requested) in before.items():
        n, after, count, total = costs[key]
        assert size == n and min(ir, after) > 0 and count <= calls and total <= requested
    delta = {k: 100 * (v[1] / before[k][1] - 1) for k, v in costs.items()}
    print(name, "Ir change for nine words and doubles", *(f"{delta[k]:+.2f}%" for k in targets),
          "over 1%", [k for k in delta if delta[k] > 1])

for round_set, runs in enumerate(data["runs"], 1):
    assert len(runs) == 8
    for i in (0, 4):
        for col in zip(*runs[i:i+4], strict=True):
            assert set(col) == set(runs[0]) and len(set(col)) == 4
    for run in runs:
        for values in run.values():
            assert len(values) == 9 and values.keys() <= before.keys()
            for k, (size, n, cpu, elapsed, p50, p99) in values.items():
                assert size == before[k][0] and [size, n] == run["current"][k][:2]
                assert min(n, cpu, elapsed, p50) > 0 and p99 >= p50
    for name in sorted(trials.keys() & runs[0].keys()):
        print(round_set, name, "paired CPU, baseline / trial",
              *(round(median(r["current"][k][2] / r[name][k][2] for r in runs), 3) for k in targets))
