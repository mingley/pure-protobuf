"""A/A/B check of unrelated paths with longer windows and balanced arm order."""
import itertools
import json
from pathlib import Path
import random
from statistics import median
import sys

from common import measure
from compare import fixed

CASES = ("constset16", "cached16", "parse16", "parse256", "read16",
         "read256", "push1", "segments8", "append16", "refill16", "refill256")
ORDER = list(itertools.permutations(("base", "same", "new")))


def check(case, arm, block):
    variant = "base" if arm == "same" else arm
    if case.startswith("refill"):
        return fixed(variant, "refill", int(case[6:]), 7000)
    n, cpu, wall, *_ = measure.sample(variant, "pbrs", case, "cpu", block)
    return [int(cpu) / n, int(wall) / n]


def capture():
    before = measure.cgroup()
    rows = []
    measure.CASES = {k: n * 6 for k, n in measure.CASES.items()}
    for block in range(24):
        cases = list(enumerate(CASES))
        random.Random(131 + block).shuffle(cases)
        for i, case in cases:
            row = {arm: check(case, arm, block) for arm in ORDER[(i + block) % 6]}
            rows.append(dict(block=block, case=case, data=row))
    delta = {k: v - before[k] for k, v in measure.cgroup().items()}
    Path("controls.json").write_text(json.dumps(dict(rows=rows, cgroup_delta=delta)) + "\n")


def report():
    rows = json.loads(Path("controls.json").read_text())["rows"]
    assert len(rows) == len(CASES) * 24
    for i, case in enumerate(CASES):
        selected = [r for r in rows if r["case"] == case]
        assert [r["block"] for r in selected] == list(range(24))
        assert all(tuple(r["data"]) == ORDER[(i + r["block"]) % 6] for r in selected)
        for idx, metric in enumerate(("cpu", "wall")):
            base, same, new = [[r["data"][arm][idx] for r in selected]
                               for arm in ("base", "same", "new")]
            assert min(base + same + new) > 0
            aa = [b / a - 1 for a, b in zip(base, same)]
            changes = [2 * c / (a + b) - 1 for a, b, c in zip(base, same, new)]
            print(f"{case:12} {metric} A/A {median(aa):+.2%}  "
                  f"new/mean(base,same) {median(changes):+.2%}  "
                  f"{sum(x < 0 for x in changes)}/24")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run without -O")
    if "--capture" in sys.argv:
        capture()
    report()
