"""Replay all 17 reads and measure descriptor setup separately."""
import csv
from itertools import product
from pathlib import Path
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "reflection-packed-insert"))
from compare import CASES, capture, read, show

SIDES = ("before", "after")
HEADER = ["pool", "fields", "input", "reads", "requests", "requested", "held",
          *(f"batch{i}_ns" for i in range(1, 9))]


def record_setup():
    times = {side: [] for side in SIDES}
    for order in (SIDES, SIDES[::-1]) * 4:
        for side in order:
            rows = subprocess.check_output([f"./{side}/setup"], text=True).splitlines()
            times[side].append(list(csv.reader(rows)))
    for side in SIDES:
        with open(f"{side}/memory.csv") as f:
            memory = list(csv.reader(f))
        with open(f"{side}/setup.csv", "w", newline="") as f:
            out = csv.writer(f, lineterminator="\n")
            out.writerow(HEADER)
            for costs, *runs in zip(memory, *times[side], strict=True):
                assert all(row[:4] == costs[:4] for row in runs)
                out.writerow(costs + [r[4] for r in runs])


def setup(path):
    with path.open() as f:
        header, *rows = csv.reader(f)
    assert header == HEADER
    labels = product(("1", "9", "16", "17", "24", "32", "256", "1024"),
                     ("warm", "second", "fresh", "standalone", "foreign"), ("empty", "scalar"))
    for (width, owner, kind), row in zip(labels, rows, strict=True):
        mode, fields, wire, n, calls, requested, held, *times = row
        assert (fields, mode, wire) == (width, owner, kind)
        assert int(n) > 0 and len(times) == 8 and min(map(int, times)) > 0
        assert int(calls) >= 0 and 0 <= int(held) <= int(requested)
        yield row[:4], median(map(int, times)) / int(n), (int(calls), int(requested), int(held))


def pools(path):
    with path.open() as f:
        rows = list(csv.reader(f))
    labels = product(("0", "9"), ("1", "8", "64", "1024"), ("register", "first", "rest", "warm"))
    for label, row in zip(labels, rows, strict=True):
        assert tuple(row[:3]) == label
        calls, requested, retained = map(int, row[3:])
        assert requested >= calls >= 0 and retained > 0
        yield label, (calls, requested, retained)


def report(folder):
    show(folder)
    old, new = (read(folder / s / "data.json.gz")["cost"]["pbrs"] for s in SIDES)
    for case in CASES:
        before, after = old[case], new[case]
        limit = 0.98 if case == "empty" else 1.01
        assert sum(after["ir_256"].values()) <= sum(before["ir_256"].values()) * limit, case
        assert after["requests"] <= before["requests"], case
        assert after["requested"] <= before["requested"], case
    pairs = read(folder / "paired.json.gz")["pairs"]
    ratios = {k: [p["peer"][k][2] / p["new"][k][2] for p in pairs] for k in CASES}
    print("Less CPU in every block", [k for k, r in ratios.items() if min(r) > 1])
    print("More CPU in every block", [k for k, r in ratios.items() if max(r) < 1])
    print("At least 3x in every block", [k for k, r in ratios.items() if min(r) >= 3])
    print("pbrs before/after, CPU ns per read, requests, requested and retained bytes")
    for a, b in zip(*(setup(folder / s / "setup.csv") for s in SIDES), strict=True):
        assert a[0] == b[0]
        mode, fields, wire, _ = a[0]
        assert all(x >= y for x, y in zip(a[2], b[2])), a[0]
        print(f"{mode:11} {fields:4} {wire:6} {a[1]:9.1f}/{b[1]:9.1f}",
              *(f"{x}/{y}" for x, y in zip(a[2], b[2])))
    print("Pool width, messages, phase, requests, requested and retained bytes before/after")
    for a, b in zip(*(pools(folder / s / "pool.csv") for s in SIDES), strict=True):
        assert a[0] == b[0]
        print(*a[0], *(f"{x}/{y}" for x, y in zip(a[1], b[1])))


if __name__ == "__main__":
    if sys.argv[1:] == ["--capture"]:
        capture()
        record_setup()
        report(Path.cwd())
    else:
        report(Path(sys.argv[1]) if len(sys.argv) == 2 else HERE)
