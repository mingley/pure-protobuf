"""Validate the two builds and summarize the longer, shuffled size controls."""
from itertools import permutations
from pathlib import Path
from random import Random
import os
import subprocess
from runpy import run_path
from statistics import median
import json
import sys

HERE = Path(__file__).resolve().parent
previous = run_path(str(HERE.parent / "varints/check.py"))
CASES = ("f2-256", "suffix-wide", "empty", "mixed-256")


def jobs():
    rows = [(case, order) for case in CASES for order in permutations(("base", "sham", "final"))]
    Random(20261216).shuffle(rows)
    return rows


def measure(root):
    assert len(os.sched_getaffinity(0)) == 1
    for case, order in jobs():
        row = {}
        for arm in order:
            executable = root / ("base" if arm == "sham" else arm) / "control"
            row[arm] = list(map(int, subprocess.check_output(
                [executable, root / "data" / case, "512", "4096"]).split()))
        print(json.dumps([case, row], separators=(",", ":")), flush=True)


def report(root):
    for label in ("a", "b"):
        folder = root / label
        previous["check"](folder)
        before, after = (previous["profiles"](folder / f"{arm}.jsonl") for arm in ("base", "final"))
        for case in ("varint", "long-pair", "negative-first", "small-long-pair", "mixed-1", "mixed-256"):
            key = case, "size"
            old, new = (profile[key]["instructions"] for profile in (before, after))
            assert new <= old * 0.98
            print(label, case, "size", old, new)
    rows = {case: [] for case in CASES}
    series = [root]
    if (root / "repeat").is_dir():
        series.append(root / "repeat")
    calls = []
    for folder in series:
        for label in ("a2", "b2", "b1", "a1"):
            samples = (folder / f"control-{label}.jsonl").read_text().splitlines()
            for (case, values), expected in zip(map(json.loads, samples), jobs(), strict=True):
                assert (case, tuple(values)) == expected
                for cpu, p50, p99 in values.values():
                    assert cpu > 0 and 0 < p50 <= p99
                rows[case].append(values)
            run = json.loads((folder / f"{label}.json").read_text())
            assert run["throttles"] == 0 and run["calls"] == 65536
            samples = [v for case, mode, v in run["rows"] if (case, mode) == ("varint", "batch")]
            assert len(samples) == 6
            calls.extend(samples)
    print("120 int64s, batched paired speedup", median(v["base"][0] / v["final"][0] for v in calls),
          "wins", sum(v["base"][0] > v["final"][0] for v in calls),
          ">=1.5x earlier Rust", sum(2*v["base"][0] >= 3*v["final"][0] for v in calls), "/", len(calls))
    for case, samples in rows.items():
        assert len(samples) == 24 * len(series)
        print(case, "paired old/repeat, old/new and old/new wins",
              *(round(median(r["base"][0]/r[k][0] for r in samples), 5) for k in ("sham", "final")),
              sum(r["base"][0] > r["final"][0] for r in samples))


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run without -O")
    if sys.argv[1:2] == ["--capture"]:
        measure(Path(sys.argv[2]))
    else:
        report(Path(sys.argv[1]) if len(sys.argv) > 1 else HERE)
