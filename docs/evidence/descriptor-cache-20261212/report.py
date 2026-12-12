"""Reproduce the local descriptor-loading report or time a new build."""
import itertools
import json
from pathlib import Path
import random
from statistics import median
import subprocess
import sys
from loads import SCHEMAS, MODES, command

CASES = list(itertools.product(SCHEMAS, MODES))
LABELS = ("base", "trial", "control")
ROUNDS = 12


def batch(schema, mode):
    if mode.endswith("cold"):
        return 1
    return SCHEMAS[schema][1 if mode == "hit" else 2]


def capture(path):
    rng = random.Random(1801)
    records = {case: [] for case in CASES}
    for i in range(ROUNDS):
        for case in rng.sample(CASES, len(CASES)):
            schema, mode = case
            if mode.startswith("peer"):
                order = ("peer",)
            else:
                order = LABELS if i % 6 < 3 else LABELS[::-1]
                k = i % 3
                order = order[k:] + order[:k]
            row = {}
            for label in order:
                build = "trial" if label == "trial" else "base"
                cmd = command(build, "cpu", *case, batch(*case))
                row[label] = list(map(int, subprocess.check_output(cmd).split(b",")))
            records[case].append(row)
    with path.open("x") as f:
        json.dump([[*key, rows] for key, rows in records.items()], f, separators=(",", ":"))
        f.write("\n")


def show(folder):
    def load(file):
        return json.loads((folder / (file + ".json")).read_text())

    def ir(row):
        n, first, second = row[2]
        if n <= 0 or first >= second:
            raise ValueError(row)
        return (second - first) / n

    print("fixture, load, median (CPU ns, wall ns), allocations (calls, requested, returned)")
    print("For pbrs also before/after and control/before paired ratios and instructions.")
    for case, a, b, record in zip(CASES, load("base"), load("trial"), load("samples"), strict=True):
        if any(tuple(row[:2]) != case for row in (a, b, record)):
            raise ValueError(case)
        if a[3:] != b[3:] or len(a) != 6 or len(b) != 6 or min(a[3:]) < 0:
            raise ValueError((a, b))
        rows = record[2]
        peer = case[1].startswith("peer")
        labels = ("peer",) if peer else LABELS
        if len(rows) != ROUNDS or any(set(row) != set(labels) for row in rows):
            raise ValueError(case)
        if any(len(t) != 2 or min(t) <= 0 for row in rows for t in row.values()):
            raise ValueError(case)
        n = batch(*case)

        def paired(num, den):
            return tuple(round(median(r[num][j] / r[den][j] for r in rows), 4) for j in (0, 1))

        times = [tuple(round(median(r[k][j] for r in rows) / n, 2)
                       for j in (0, 1)) for k in labels[:2]]
        summary = [] if peer else [paired("base", "trial"), paired("control", "base")]
        if case[1] in ("hit", "collision"):
            summary.extend([ir(a), ir(b), f"{100 * (ir(b) / ir(a) - 1):+.2f}%"])
        print(*case, *times, a[3:], *summary)


if __name__ == "__main__":
    if sys.argv[1:] == ["--capture"]:
        capture(Path("samples.json"))
        show(Path("."))
    else:
        show(Path(sys.argv[1]))
