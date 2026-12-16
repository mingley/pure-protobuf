"""Longer CPU checks for short size controls, retaining every process order."""
from itertools import permutations
import json
import os
from pathlib import Path
from random import Random
from runpy import run_path
from statistics import median
from subprocess import check_output
import sys

HERE = Path(__file__).resolve().parent
timers = run_path(str(HERE.parent / "sizing" / "timers.py"))
ROLES = timers["ROLES"]
CASES = ("f2-256", "long-pair")
MODES = {"original": ("size", 262144), "batch": (256, 4096)}


def schedule():
    rows = [(case, mode, order) for case in CASES for mode in MODES
            for order in permutations(ROLES) for _ in range(2)]
    Random(20261216).shuffle(rows)
    return rows


def capture(root):
    cpu, = os.sched_getaffinity(0)
    start = timers["throttles"]()
    results = []
    for case, mode, order in schedule():
        values = {}
        for role in order:
            exe = timers["executable"](root, case, mode, role)
            cmd = [exe, root / "data" / case, *map(str, MODES[mode])]
            values[role] = list(map(int, check_output(cmd).split()))
        results.append((case, mode, values))
    print(json.dumps(dict(cpu=cpu, throttles=timers["throttles"]()-start, rows=results),
                     separators=(",", ":")))


def report(root):
    for key in ("a2", "b1"):
        run = json.loads((root / f"long-{key}.json").read_text())
        assert run["cpu"] == json.loads((root / f"{key}.json").read_text())["cpu"]
        assert run["throttles"] == 0
        for (case, mode, row), job in zip(run["rows"], schedule(), strict=True):
            assert (case, mode, tuple(row)) == job
            for cpu, p50, p99 in row.values():
                assert 0 < cpu and 0 < p50 <= p99
        for case in CASES:
            for mode in MODES:
                n = 262144 if mode == "original" else 256 * 4096
                rows = [r for c, m, r in run["rows"] if (c, m) == (case, mode)]
                print(key, case, mode,
                      *(round(median(r[a][0] for r in rows)/n, 2) for a in ROLES),
                      *(round(median(r["base"][0]/r[a][0] for r in rows), 4) for a in ROLES[1:]),
                      sum(r["base"][0] > r["final"][0] for r in rows), "wins of", len(rows))


def table(root):
    # Use the four checked schedules, with equal weight per process order.
    main = [json.loads((root / f"{key}.json").read_text()) for key in ("a2", "b2", "b1", "a1")]
    for run in main:
        assert run["throttles"] == 0 and run["calls"] == timers["CALLS"]
        for (c, m, r), job in zip(run["rows"], timers["jobs"](), strict=True):
            assert (c, m, tuple(r)) == job
    print("CPU per call, ns. Medians of stock, stock repeat, revised, A/A, A/B, wins")
    for case, mode in timers["MODES"]:
        rows = [r for run in main for c, m, r in run["rows"] if (c, m) == (case, mode)]
        assert len(rows) == 24
        print(case, mode,
              *(round(median(r[a][0] for r in rows)/timers["CALLS"], 2) for a in ROLES),
              *(round(median(r["base"][0]/r[a][0] for r in rows), 3) for a in ROLES[1:]),
              sum(r["base"][0] > r["final"][0] for r in rows))

if __name__ == "__main__":
    if sys.argv[1:2] == ["--capture"]:
        capture(Path(sys.argv[2]))
    else:
        folder = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE
        report(folder)
        table(folder)
