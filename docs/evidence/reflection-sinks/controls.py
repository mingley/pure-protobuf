"""Check CPU losses against the prior writer in closely spaced AB/BA pairs."""
import json
from pathlib import Path
from statistics import median
from subprocess import check_output
import sys

root = Path(sys.argv[1])
folder = sys.argv[2]
assert folder in ("vector", "release")
path = root / folder / "controls.json"
keys = ("expanded/fresh", "scalar/reuse", "several/reuse", "nested/reuse",
        "words/reuse", "double/reuse")
orders = [("base", "trial"), ("trial", "base")] * 12
if sys.argv[3:] == ["capture"]:
    pairs = []
    for order in orders:
        pair = {}
        for side in order:
            output = check_output([f"./{side}.cpu", "native", "time"], cwd=path.parent, text=True)
            pair[side] = {row[0]: list(map(int, row[1:])) for line in output.splitlines()
                          if (row := line.split())[0] in keys}
        pairs.append(pair)
    path.write_text(json.dumps(pairs) + "\n")
pairs = json.loads(path.read_text())
assert [tuple(p) for p in pairs] == orders
costs = json.loads((root / "vector" / "base.json").read_text())
print(folder, "recheck against previous writer")
for key in keys:
    for pair in pairs:
        for block in pair.values():
            assert set(block) == set(keys)
            size, n, cpu, elapsed, p50, p99 = block[key]
            assert size == costs[key][0] and n == min(60_000, max(2000, 3_000_000 // (size + 32)))
            assert cpu > 0 and elapsed > 0 and 0 < p50 <= p99
    ratios = [p["base"][key][2] / p["trial"][key][2] for p in pairs]
    print(key, "paired CPU B/T", round(median(ratios), 3), "wins", sum(r > 1 for r in ratios), "/", len(ratios))
