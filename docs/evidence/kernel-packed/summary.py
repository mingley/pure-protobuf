"""Combine medians and heap profiles, retaining all measured controls."""
from pathlib import Path
from statistics import median
import json
import sys


def rows(path):
    return [json.loads(s) for s in path.read_text().splitlines()]


def combine(work):
    times = rows(work / "timing.jsonl")
    for role in ("base", "final"):
        for row in rows(work / (role + ".jsonl")):
            if "instructions" not in row:
                continue
            matches = [s for s in times if s["role"] == role and s["case"] == row["case"] and s["op"] == row["op"]]
            assert len(matches) == 8
            for key in ("cpu_ns", "p50_ns", "p99_ns"):
                row[key] = round(median(s[key] for s in matches), 2)
            # Preserve every paired observation. Timing.py determines order and batch sizes.
            row["samples"] = [[s["cpu_ns"], s["p50_ns"], s["p99_ns"]] for s in matches]
            print(json.dumps(dict(role=role, **row), separators=(",", ":")))


if __name__ == "__main__":
    combine(Path(sys.argv[1]))
