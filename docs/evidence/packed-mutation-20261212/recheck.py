"""Repeat the warm targets and controls on three allowed CPUs in alternating order."""
import argparse
import json
import os
from pathlib import Path
from statistics import median

from check import compare

CASES = [
    ("reuse", 64, 3_000_000), ("reuse", 256, 1_500_000), ("edit", 64, 4_000_000),
    ("copy", 0, 1_500_000), ("append", 64, 750_000), ("roundtrip", 64, 100_000),
]
CONTROLS = [("roundtrip", 0, 400_000), ("copy", 64, 1_000_000), ("tags", 64, 65_000)]


def capture(cases):
    cores = sorted(os.sched_getaffinity(0))[-3:]
    if len(cores) != 3:
        raise ValueError("three allowed CPUs required")
    for core in cores:
        os.sched_setaffinity(0, {core})
        for i in range(8):
            for j, (op, n, count) in enumerate(cases):
                order = ("base", "candidate") if (i + j) % 2 == 0 else ("candidate", "base")
                times = {p: compare.run(p, op, n, "cpu", count) for p in order}
                yield [core, i, op, n, count, times["base"], times["candidate"]]


def report(rows, cases):
    cores = sorted({row[0] for row in rows})
    if len(cores) != 3:
        raise ValueError("expected three CPUs")
    expected = [[cpu, i, *case] for cpu in cores for i in range(8) for case in cases]
    samples = {(op, n): [] for op, n, _ in cases}
    for row, key in zip(rows, expected, strict=True):
        cpu, _, op, n, count, (b, bw), (c, cw) = row
        if row[:5] != key or min(b, bw, c, cw) <= 0:
            raise ValueError("missing or invalid timing")
        samples[op, n].append((cpu, b / count, c / count))
    print("case | median CPU ns before / after | paired CPU ratios by CPU | wins / 24")
    for key, pairs in samples.items():
        by_core = [median(b / c for k, b, c in pairs if k == cpu) for cpu in cores]
        _, before, after = map(median, zip(*pairs))
        print(*key, f"| {before:.2f} / {after:.2f} |",
              *(f"{x:.3f}" for x in by_core), "|", sum(c < b for _, b, c in pairs))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    parser.add_argument("--controls", action="store_true", help="repeat three slower controls")
    args = parser.parse_args()
    cases = CONTROLS if args.controls else CASES
    name = "controls.json" if args.controls else "recheck.json"
    if args.run:
        with Path(name).open("x") as output:
            data = list(capture(cases))
            json.dump(data, output, separators=(",", ":"))
            output.write("\n")
    else:
        data = json.loads(Path(__file__).with_name(name).read_text())
    report(data, cases)
