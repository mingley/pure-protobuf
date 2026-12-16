"""A/A/B short-write controls, measured in separate balanced processes."""
from pathlib import Path
import itertools
import json
import os
import random
import subprocess
import sys
from statistics import median


def run(work, candidate):
    assert len(os.sched_getaffinity(0)) == 1
    jobs = [(name, order) for name in ("empty", "scalar", "f2-1", "f6-1", "long-pair", "mixed-1")
            for order in itertools.permutations(("base", "sham", "final"))]
    random.Random(20261217).shuffle(jobs)
    for name, order in jobs:
        src = work / "data" / name
        row = dict(case=name, order=order)
        for role in order:
            exe = work / (candidate if role == "final" else "base")
            count = 524288
            total, digest = map(int, subprocess.check_output([
                exe / "pbrs", src, str(count)], text=True).split())
            assert digest == count * src.stat().st_size
            _, p50, p99 = map(int, subprocess.check_output([
                exe / "time", src, "write", "65536"], text=True).split())
            row[role] = [total / count, p50, p99]
        print(json.dumps(row, separators=(",", ":")), flush=True)


def report(path):
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    for name in sorted({r["case"] for r in rows}):
        samples = [r for r in rows if r["case"] == name]
        roles = ("base", "sham", "final")
        assert sorted(tuple(r["order"]) for r in samples) == sorted(itertools.permutations(roles))
        for role in roles:
            values = [round(median(r[role][i] for r in samples), 2) for i in range(3)]
            print(name, role, *values)


if __name__ == "__main__":
    if sys.argv[1] == "--report":
        report(Path(sys.argv[2]))
    else:
        run(Path(sys.argv[1]), sys.argv[2] if len(sys.argv) > 2 else "final")
