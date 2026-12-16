"""Check clock-free batched writes and single-call wall tails on short inputs."""
from pathlib import Path
import sys
import json
import random
import subprocess
from statistics import median

def run(work):
    jobs = [(name, first) for name in ("empty", "scalar", "f2-1", "f6-1", "long-pair", "mixed-1")
            for first in ("base", "final") for _ in range(6)]
    random.Random(20261216).shuffle(jobs)
    for name, first in jobs:
        src = work / "data" / name
        row = dict(case=name, first=first)
        for role in (first, "base" if first == "final" else "final"):
            count = 262144
            total, digest = map(int, subprocess.check_output([
                work / role / "pbrs", src, str(count)], text=True).split())
            assert digest == count * src.stat().st_size
            _, p50, p99 = map(int, subprocess.check_output([
                work / role / "time", src, "write", "65536"], text=True).split())
            row[role] = [total/count, p50, p99]
        print(json.dumps(row, separators=(",", ":")), flush=True)

def report(path):
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    for name in sorted(set(r["case"] for r in rows)):
        samples = [r for r in rows if r["case"] == name]
        for role in ("base","final"):
            assert len(samples) == 12 and sum(s["first"] == role for s in samples) == 6
            print(name, role, *(round(median(s[role][i] for s in samples),2) for i in range(3)))

if __name__ == "__main__":
    if sys.argv[1] == "--report":
        report(Path(sys.argv[2]))
    else:
        run(Path(sys.argv[1]))
