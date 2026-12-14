"""Replay a short comparison of two cutoffs in the debug-info 1 release build."""
import gzip
from itertools import permutations
import json
from pathlib import Path
from statistics import median
import sys

labels = ("current", "checked", "two-block")
file = Path(__file__).resolve().with_name("cutoff.json.gz")
if not __debug__ or sys.argv[1:] not in ([], ["--measure"], ["--repeat"]):
    sys.exit("usage: python3 -B cutoff.py [--measure | --repeat]")
if sys.argv[1:] == ["--repeat"]:
    file = file.with_name("cutoff-repeat.json.gz")
elif sys.argv[1:] == ["--measure"]:
    sys.path.insert(0, str(Path.cwd()))
    from timing import sample

    file = Path("cutoff.json.gz")
    rows = [{s: sample(s, "1") for s in order} for order in permutations(labels)]
    file.write_bytes(gzip.compress(json.dumps(rows).encode(), mtime=0))

rows = json.loads(gzip.decompress(file.read_bytes()))
costs = {s: json.loads(file.with_name(s + ".json").read_text()) for s in labels}
for run, order in zip(rows, permutations(labels), strict=True):
    assert tuple(run) == order
    for side in labels:
        assert list(run[side]) == list(costs[side])
        for k, (size, n, cpu, elapsed, p50, p99) in run[side].items():
            assert size == costs[side][k][0] and min(cpu, elapsed, p50) > 0 and p99 >= p50
            assert [size, n] == run["current"][k][:2]

print("case, instructions per operation (baseline, 8, 16), paired CPU (baseline / 8, baseline / 16)")
for k in ("words-7/length", "words-8/length", "words-9/length", "words-15/length",
          "words-16/length", "words/length", "double-9/length", "double-15/length",
          "several-9/length", "double/length", "one/reuse"):
    print(k, *(round(costs[s][k][1] / 256) for s in labels),
          *(round(median(r["current"][k][2] / r[s][k][2] for r in rows), 3) for s in labels[1:]))
