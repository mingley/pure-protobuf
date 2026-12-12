"""Repeat the complete comparison in alternating baseline/candidate order."""
import argparse
import json
import os
from pathlib import Path
from statistics import median
from compare import CASES, run


def schedule():
    for block in range(8):
        for j, (op, size) in enumerate(CASES):
            n = 125000 if op in ("roundtrip", "tags", "read") else 500000
            yield block, op, size, n, (block + j) % 2


def capture():
    os.sched_setaffinity(0, {max(os.sched_getaffinity(0))})
    for job in schedule():
        _, op, size, n, rev = job
        order = ("candidate", "base") if rev else ("base", "candidate")
        times = {p: run(p, op, size, "cpu", n) for p in order}
        yield [*job, *times["base"], *times["candidate"]]


def report(rows):
    by_case = {key: [] for key in CASES}
    for row, job in zip(rows, schedule(), strict=True):
        if tuple(row[:5]) != job or len(row) != 9 or min(row[5:]) <= 0:
            raise ValueError("Missing or invalid timing")
        _, op, size, n, _, b, bw, c, cw = row
        by_case[op, size].append((b / n, c / n))
    for key, pairs in by_case.items():
        ratios = [b / c for b, c in pairs]
        print(*key, *(round(median(t), 2) for t in zip(*pairs)),
              f"median paired base / candidate {median(ratios):.3f}",
              sum(r > 1 for r in ratios), "of 8 faster")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    if parser.parse_args().run:
        rows = list(capture())
        with Path("repeat.json").open("x") as out:
            json.dump(rows, out, separators=(",", ":"))
            out.write("\n")
    else:
        rows = json.loads(Path(__file__).with_name("repeat.json").read_text())
    report(rows)
