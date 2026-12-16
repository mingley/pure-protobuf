"""Six balanced A/A/B permutations per size-only case, seeded random order."""
import itertools
import json
import os
from pathlib import Path
import random
import subprocess
import sys


def run(work):
    assert len(os.sched_getaffinity(0)) == 1
    rng = random.Random(20261216)
    blocks, count = 1024, 4096
    order = [(name, roles) for name in ("empty", "scalar", "long-pair", "small-long-pair")
             for roles in itertools.permutations(("base", "sham", "final"))]
    rng.shuffle(order)
    for i, (name, roles) in enumerate(order):
        for role in roles:
            tool = work / ("base" if role == "sham" else role) / "control"
            cpu, p50, p99 = map(int, subprocess.check_output([
                tool, work / "data" / name, str(blocks), str(count)], text=True).split())
            row = dict(run=i, case=name, role=role, cpu_ns=cpu, p50_ns=p50, p99_ns=p99)
            print(json.dumps(row, separators=(",", ":")), flush=True)


if __name__ == "__main__":
    run(Path(sys.argv[1]))
