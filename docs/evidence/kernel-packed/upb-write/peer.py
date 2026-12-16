"""Measure an unchanged Batch with symmetric fresh destination lifetimes."""
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess
import sys

CASES = {"f2-256": 262144, "f3-256": 262144, "f6-256": 262144, "mixed-256": 65536}
SEED = 20261216


def schedule():
    jobs = [(case, first) for _ in range(6) for case in CASES for first in ("pbrs", "upb")]
    random.Random(SEED).shuffle(jobs)
    return jobs


def measure(work):
    assert len(os.sched_getaffinity(0)) == 1
    for name, first in schedule():
        src = work / "data" / name
        n = CASES[name]
        row = dict(case=name, first=first, n=n)
        for role in (first, "pbrs" if first == "upb" else "upb"):
            cmd = [work / "pbrs"] if role == "pbrs" else [work / "peer", work / "desc"]
            cpu, digest = map(int, subprocess.check_output([*cmd, src, str(n)], text=True).split())
            if digest != n * src.stat().st_size or cpu <= 0:
                raise ValueError(f"bad measurement for {name} with {role}")
            row[role] = cpu
        print(json.dumps(row, separators=(",", ":")), flush=True)


def report(path):
    samples = [json.loads(line) for line in path.read_text().splitlines()]
    if [(v["case"], v["first"]) for v in samples] != schedule():
        raise ValueError("missing, unordered or duplicated sample")
    rng = random.Random(SEED)
    for name, n in CASES.items():
        rows = [s for s in samples if s["case"] == name]
        assert all(r["n"] == n and min(r["pbrs"], r["upb"]) > 0 for r in rows)
        upb = [r["upb"] / n for r in rows]
        pbrs = [r["pbrs"] / n for r in rows]
        ratios = [a / b for a, b in zip(upb, pbrs)]
        draws = [rng.choices(range(len(rows)), k=len(rows)) for _ in range(10000)]

        def interval(values):
            medians = sorted(median(values[i] for i in draw) for draw in draws)
            return tuple(round(x, 4) for x in (median(values), medians[249], medians[9749]))

        by_order = {role: round(median(v for v, s in zip(ratios, rows) if s["first"] == role), 4)
                    for role in ("pbrs", "upb")}
        print(name, "upb", interval(upb), "pbrs", interval(pbrs), "ratio", interval(ratios),
              "by first", by_order, "pbrs faster", sum(r > 1 for r in ratios), "/", len(ratios))


if __name__ == "__main__":
    if sys.argv[1] == "--report":
        report(Path(sys.argv[2]))
    else:
        measure(Path(sys.argv[1]))
