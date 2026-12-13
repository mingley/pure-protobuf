"""Collect six balanced rounds or summarize the archived dev-loop samples."""
from itertools import permutations
import json
from pathlib import Path
from statistics import median
from subprocess import check_output
import sys

programs = {"base": ["./base.cpu", "native"], "trial": ["./trial.cpu", "native"],
            "peer": ["./base.cpu", "peer"]}
if sys.argv[1:] not in ([], ["repeat"], ["capture"], ["capture", "repeat"]):
    sys.exit("usage: study.py [capture] [repeat]")
capture = "capture" in sys.argv[1:]
filename = "repeat.json" if "repeat" in sys.argv[1:] else "runs.json"
folder = Path.cwd() if capture else Path(__file__).resolve().parent
costs = {name: json.loads((folder / (name + ".json")).read_text()) for name in programs}
keys = list(costs["base"])
assert len(keys) == 28 and all(list(rows) == keys for rows in costs.values())
for key in keys:
    for rows in costs.values():
        size, ir, count, requested = rows[key]
        assert ir > 0 and size >= 0 and requested >= count >= 0
        assert size == costs["base"][key][0]
if capture:
    runs = []
    for order in permutations(programs):
        block = {}
        for name in order:
            output = check_output([*programs[name], "time"], text=True)
            block[name] = {row[0]: list(map(int, row[1:])) for row in
                           (line.split() for line in output.splitlines())}
        runs.append(block)
    (folder / filename).write_text("\n".join(["["] + [
        json.dumps(block) + ("," if i < 5 else "") for i, block in enumerate(runs)] + ["]", ""]))
runs = json.loads((folder / filename).read_text())
assert [tuple(r) for r in runs] == list(permutations(programs))
for block in runs:
    for name, rows in block.items():
        assert list(rows) == keys
        for key, (size, n, cpu, wall, p50, p99) in rows.items():
            assert size == costs[name][key][0] == costs["base"][key][0]
            assert n == min(60_000, max(2000, 3_000_000 // (size + 32)))
            assert cpu > 0 and wall > 0 and 0 < p50 <= p99
print("case             Ir change   alloc B/T/P    CPU ns B/T/P       elapsed ns B/T/P    p50 B/T/P        p99 B/T/P       base/trial  peer/trial")
for key in keys:
    before, after, peer = (c[key] for c in costs.values())
    change = (after[1] / before[1] - 1) * 100
    metrics = []
    for i in range(2, 6):
        def value(block, name):
            row = block[name][key]
            return row[i] / (row[1] if i < 4 else 1)
        metrics.append("/".join(str(round(median(value(b, name) for b in runs))) for name in programs))
    def ratio(name):
        return median((b[name][key][2] / b["trial"][key][2]) for b in runs)
    alloc = "/".join(str(row[2]) for row in [before, after, peer])
    print(f"{key:16} {change:+6.2f}%   {alloc:12} {metrics[0]:19} {metrics[1]:19} "
          f"{metrics[2]:16} {metrics[3]:16} {ratio('base'):6.3f}      {ratio('peer'):6.3f}")

if not capture and filename == "repeat.json":
    first = json.loads((folder / "runs.json").read_text())
    for group, subset in [("all", keys), ("packed", [k for k in keys if k.split("/")[0] in
            {"one", "short", "ids", "mixed", "wide", "words", "double", "sint", "bool"}])]:
        def minimum_ratio(key, columns):
            return min(median(b["peer"][key][i] / b["trial"][key][i] for b in blocks)
                       for blocks in (first, runs) for i in columns)
        cpu = [minimum_ratio(key, [2]) for key in subset]
        both = [minimum_ratio(key, range(2, 6)) for key in subset]
        print(group, len(subset), "cases in both captures, CPU wins", sum(x > 1 for x in cpu),
              "3x CPU", sum(x >= 3 for x in cpu), "3x CPU, wall, p50 and p99", sum(x >= 3 for x in both))
