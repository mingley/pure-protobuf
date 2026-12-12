"""Check the cost of replacing a fresh field with an empty one across three CPUs."""
import argparse
import json
import os
from pathlib import Path
from statistics import median

from measure import compare

N = 1_500_000


def measure():
    cpus = sorted(os.sched_getaffinity(0))
    if len(cpus) < 3:
        raise ValueError("need at least three allowed CPUs for the empty-field repeat")
    for i in range(24):
        cpu = cpus[-1 - i // 8]
        os.sched_setaffinity(0, {cpu})
        order = ("candidate", "base") if i % 2 else ("base", "candidate")
        times = {p: compare.run(p, "copy", 0, "cpu", N) for p in order}
        yield [i, cpu, times["base"], times["candidate"]]


def report(rows):
    if len(rows) != 24 or len({r[1] for r in rows}) != 3:
        raise ValueError("expected eight pairs per CPU")
    for k in range(0, 24, 8):
        group = rows[k:k + 8]
        cpu = group[0][1]
        for i, (index, core, baseline, current) in enumerate(group, k):
            if i != index or core != cpu or min(*baseline, *current) <= 0:
                raise ValueError("out of order or invalid timing")
        ratios = [a[0] / b[0] for _, _, a, b in group]
        print("CPU", cpu, "median ns", *(round(median(r[j][0] / N for r in group), 3)
                                        for j in (2, 3)),
              "median paired base / candidate", round(median(ratios), 3),
              sum(r > 1 for r in ratios), "of 8 faster")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--run", action="store_true")
    mode.add_argument("--trial", choices=("inline", "prepared", "outlined"), help="replay a rejected trial")
    args = parser.parse_args()
    if args.run:
        rows = list(measure())
        with Path("empty.json").open("x") as out:
            json.dump(rows, out, separators=(",", ":"))
            out.write("\n")
    else:
        name = f"{args.trial}-empty.json" if args.trial else "empty.json"
        rows = json.loads(Path(__file__).with_name(name).read_text())
    report(rows)
