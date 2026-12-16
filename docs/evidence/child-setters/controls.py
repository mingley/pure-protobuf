"""Compare two copies of each executable in every distinct order."""
from itertools import permutations
from pathlib import Path
import csv
import sys
from statistics import median
from capture import run
from repeat import stat

orders = sorted(set(permutations("AABB"))) * 6
cases = ("duplicate", "forward4")
count = 600_000
here = Path(__file__).resolve().parent
path = here / "controls.csv"
if not __debug__:
    raise SystemExit("Do not run with -O")
if sys.argv[1:] == ["--run"]:
    before = stat()
    with path.open("x", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(["round", "case", "arm", "count", "cpu_ns", "wall_ns"])
        for i, order in enumerate(orders):
            for case in cases[::1 if i % 2 else -1]:
                for arm in order:
                    cpu, wall = run("base" if arm == "A" else "new", case, "pbrs", count)
                    w.writerow([i, case, arm, count, cpu, wall])
            f.flush()
    delta = {k: v-before[k] for k, v in stat().items()}
    (here / "control-stats.txt").write_text(str(delta)+"\n")

with path.open() as f:
    rows = list(csv.DictReader(f))
assert len(rows) == len(orders)*4*len(cases)
for case in cases:
    for metric in ("cpu_ns", "wall_ns"):
        pairs = []
        for i, order in enumerate(orders):
            batch = [r for r in rows if r["case"] == case and r["round"] == str(i)]
            assert tuple(r["arm"] for r in batch) == order
            assert all(int(r["count"]) == count and float(r[metric]) > 0 for r in batch)
            a, b = [[float(r[metric]) for r in batch if r["arm"] == arm] for arm in "AB"]
            pairs.append((sum(b)/sum(a)-1, a[1]/a[0]-1, b[1]/b[0]-1))
        delta, base, trial = zip(*pairs)
        print(case, metric, "new vs base", f"{median(delta):+.2%}",
              "wins", sum(x < 0 for x in delta), "/", len(delta),
              "same executable", f"{median(base):+.2%}", f"{median(trial):+.2%}")
