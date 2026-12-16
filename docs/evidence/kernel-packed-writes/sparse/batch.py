"""Time blocks of size queries to bound overhead of the clock on individual operations."""
from itertools import permutations
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess
import sys

CASES = ("empty", "f2-1", "f2-256", "negative-first", "varint", "mixed-256")
ARMS = ("base", "sham", "final")
BLOCKS, COUNT = 256, 1024


def jobs():
    rows = [(name, order) for name in CASES for order in permutations(ARMS)]
    random.Random(20261216).shuffle(rows)
    return rows


def measure(root):
    assert len(os.sched_getaffinity(0)) == 1
    for case, order in jobs():
        row = {}
        for arm in order:
            exe = root / ("base" if arm == "sham" else arm) / "control"
            row[arm] = list(map(int, subprocess.check_output(
                [exe, root / "data" / case, str(BLOCKS), str(COUNT)]).split()))
        print(json.dumps([case, row], separators=(",", ":")), flush=True)


def report(path):
    rows = list(map(json.loads, path.read_text().splitlines()))
    for (case, row), job in zip(rows, jobs(), strict=True):
        assert (case, tuple(row)) == job
        for cpu, p50, p99 in row.values():
            assert cpu > 0 and 0 < p50 <= p99
    for name in CASES:
        sample = [row for k, row in rows if k == name]
        print(name, "CPU ns (stock, repeat, revised)",
              *(round(median(r[arm][0] for r in sample) / (BLOCKS * COUNT), 2) for arm in ARMS),
              "paired trial/stock", round(median(r["final"][0] / r["base"][0] for r in sample), 4))


if __name__ == "__main__":
    if sys.argv[1] == "--capture":
        measure(Path(sys.argv[2]))
    else:
        report(Path(sys.argv[1]))
