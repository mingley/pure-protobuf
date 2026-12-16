"""Measure many writes between timer reads, including the short p50 controls."""
import argparse
import itertools
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess

CASES = ("f2-1", "blob", "scalar/first", "scalar/alternate", "f2-256", "f3-256",
         "f6-256", "varint", "long-pair", "negative-first", "small-long-pair", "mixed-1", "mixed-256")
LONG = {"f2-1": 1048576, "blob": 524288, "scalar/first": 524288, "scalar/alternate": 65536}
ARMS = ("base", "sham", "final")


def jobs(long):
    if long:
        rows = [(case, n, order) for case, n in LONG.items()
                for order in itertools.permutations(ARMS) for _ in range(4)]
        random.Random(330).shuffle(rows)
        yield from rows
        return
    randomizer = random.Random(95171)
    items = [(case, order) for case in CASES for order in itertools.permutations(ARMS) for _ in range(2)]
    randomizer.shuffle(items)
    for case, order in items:
        yield case, 32768 if case == "mixed-256" else 131072, order


def capture(root, long):
    if len(os.sched_getaffinity(0)) != 1:
        raise ValueError("pin to a single CPU")
    for case, count, order in jobs(long):
        folder = root / Path(case).parent
        src = folder / "data" / Path(case).name
        row = {}
        for arm in order:
            binary = folder / ("base" if arm == "sham" else arm) / "pbrs"
            ns, length = map(int, subprocess.check_output([binary, src, str(count)]).split())
            if ns <= 0 or length != count * src.stat().st_size:
                raise ValueError((case, arm, ns, length))
            row[arm] = ns
        print(json.dumps([case, count, row]), flush=True)


def report(path, long):
    values = {c: [] for c in (LONG if long else CASES)}
    for (case, n, order), line in zip(jobs(long), path.read_text().splitlines(), strict=True):
        label, count, row = json.loads(line)
        if (label, count, tuple(row)) != (case, n, order) or any(type(v) is not int or v <= 0 for v in row.values()):
            raise ValueError("invalid CPU sample or launch order")
        values[case].append([row[k] / n for k in ARMS])
    print("case   original ns   repeat ns   trial ns   repeat/original   trial/mean(original,repeat)")
    for case, rows in values.items():
        times = [round(median(s), 2) for s in zip(*rows, strict=True)]
        print(case, *times, f"{median(b/a-1 for a,b,c in rows):+.2%}",
              f"{median(2*c/(a+b)-1 for a,b,c in rows):+.2%}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--capture", action="store_true")
    parser.add_argument("--long", action="store_true")
    args = parser.parse_args()
    (capture if args.capture else report)(args.path, args.long)
