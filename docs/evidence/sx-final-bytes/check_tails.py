"""Repeat the three flagged cells with paired storage controls and A/A runs."""
from itertools import permutations, product
import json
import os
from pathlib import Path
from statistics import median
import sys

from compare import invoke, rows

CASES = [("eight", "drop"), ("eight", "read"), ("64k", "drop")]
CELLS = [(case, f"{source}-{op}") for (case, op), source
         in product(CASES, ("slice", "shared"))]
NAMES = ("base", "trial", "base-again", "trial-again")
N = 10001


def schedule():
    for i, roles in enumerate(permutations(NAMES)):
        for j in range(len(CELLS)):
            yield i, *CELLS[(i+j) % len(CELLS)], roles


def run(root):
    if len(os.sched_getaffinity(0)) != 1:
        raise ValueError("pin to one CPU")
    with (root / "recheck.jsonl").open("x") as out:
        for i, c, m, roles in schedule():
            v = {r: invoke(root, r.split("-")[0], "time", c, m, N) for r in roles}
            print(json.dumps([i, c, m, v]), file=out, flush=True)


def replay(root):
    seen = {k: [] for k in CELLS}
    for _, c, m, v in rows(root, "recheck.jsonl", schedule()):
        timing = {}
        for r, (cpu, p50, p99, batch, n) in v.items():
            if n != N or batch != 1 or cpu <= 0 or not 0 < p50 <= p99:
                raise ValueError((c, m, v))
            timing[r] = [cpu / n, p50, p99]
        seen[c, m].append(timing)
    for key, pairs in seen.items():
        print(*key, "median paired CPU, p50, p99 changes and wins vs base")
        for r in NAMES[1:]:
            changes = []
            for j in range(3):
                ratios = [v[r][j] / v["base"][j] for v in pairs]
                changes.extend([f"{median(ratios)-1:+.2%}", sum(x < 1 for x in ratios)])
            print(r, *changes)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "run":
        run(Path(sys.argv[2]))
    elif len(sys.argv) <= 2:
        replay(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).parent)
    else:
        raise SystemExit("check_tails.py [RESULTS] or check_tails.py run RESULTS")
