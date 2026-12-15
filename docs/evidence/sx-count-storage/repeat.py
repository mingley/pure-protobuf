"""Recheck the two-tag experiment against the base, including an A/A control."""
from itertools import permutations
import json
import os
from pathlib import Path
import random
from statistics import median
import sys

from measure import FIXTURES, invoke, numbers

# Include every cell with >=5/6 higher tails or 6/6 higher CPU or p50,
# plus the original slice and shared full reads and first reads.
KEYS = [
    ("sx", "slice-read"), ("sx", "shared-read"),
    ("sx", "slice-first"), ("sx", "shared-first"),
    ("sx", "slice-cached"), ("sx", "slice-forward"),
    ("no-counts", "slice-drop"),
    ("only", "slice-first"), ("only", "shared-first"), ("only", "shared-read"),
    ("split", "shared-read"), ("split", "shared-cached"),
    ("next-1", "shared-read"), ("next-17", "slice-read"),
    ("last-1", "slice-read"), ("last-16", "shared-forward"),
    ("last-24", "slice-read"), ("last-24", "shared-read"),
]
ROLES = ("base", "trial", "again")


def schedule():
    rng = random.Random(3311)
    orders = list(permutations(ROLES)) * 2
    by_key = {k: rng.sample(orders, len(orders)) for k in KEYS}
    for block in range(len(orders)):
        for c, m in rng.sample(KEYS, len(KEYS)):
            yield block, c, m, 1001 if c in FIXTURES else 10001, by_key[c, m][block]


def run(root):
    if len(os.sched_getaffinity(0)) != 1:
        raise ValueError("pin to one CPU")
    with (root / "repeat.jsonl").open("x") as out:
        for i, c, m, n, order in schedule():
            t = {r: invoke(root, "base" if r == "again" else r, "time", c, m, n)
                 for r in order}
            print(json.dumps([i, c, m, t]), file=out, flush=True)


def replay(root):
    lines = (root / "repeat.jsonl").read_text().splitlines()
    results = {k: [] for k in KEYS}
    for line, (i, c, m, n, order) in zip(lines, schedule(), strict=True):
        block, case, mode, times = json.loads(line)
        if (block, case, mode, tuple(times)) != (i, c, m, order):
            raise ValueError(line)
        for row in times.values():
            cpu, p50, p99, batch, samples = numbers(row, 5)
            if not (cpu and 0 < p50 <= p99 and n == samples and batch == 1):
                raise ValueError(line)
        results[c, m].append(times)
    print("Paired CPU, p50, p99 relative to base and wins, then repeat of base vs base")
    for k, rows in results.items():
        print(*k, end="  ")
        for r in ("trial", "again"):
            for j in range(3):
                vals = [t[r][j]/t["base"][j] for t in rows]
                print(f"{median(vals)-1:+.2%}", sum(v < 1 for v in vals), end=" ")
        print()


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "run":
        run(Path(sys.argv[2]))
    elif len(sys.argv) < 3:
        replay(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).parent / "wide")
    else:
        raise SystemExit("repeat.py [RESULTS] or repeat.py run RESULTS")
