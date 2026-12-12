"""Repeat selected edit-and-encode comparisons in all six peer orders on three CPUs."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
from statistics import median
from check import compare

HERE = Path(__file__).resolve().parent
CASES = [
    ("double", 17, 300_000), ("double", 64, 180_000), ("double", 256, 80_000),
    ("short", 1024, 20_000), ("emit", 64, 110_000), ("emit", 256, 35_000),
    ("negative", 256, 16_000), ("first", 64, 60_000),
]


def blocks(cores):
    if len(cores) != 3 or cores != sorted(set(cores)):
        raise ValueError("expected three CPUs")
    for core in cores:
        for i, order in enumerate(compare.ORDERS):
            for op, n, count in CASES[i:] + CASES[:i]:
                yield core, op, n, count, order


def capture():
    for core, op, n, count, order in blocks(sorted(os.sched_getaffinity(0))[-3:]):
        os.sched_setaffinity(0, {core})
        times = {p: compare.run(p, op, n, "cpu", count) for p in order}
        yield [core, op, n, count, times]


def report(rows):
    cores = sorted({r[0] for r in rows})
    groups = {case: [] for case in CASES}
    for row, (core, op, n, count, order) in zip(rows, blocks(cores), strict=True):
        times = row[4]
        if row[:4] != [core, op, n, count] or tuple(times) != order:
            raise ValueError("incorrect case or peer order")
        if any(min(cpu, wall) <= 0 for cpu, wall in times.values()):
            raise ValueError("invalid timing")
        groups[op, n, count].append([times[p][0] / count for p in compare.PEERS])
    print("CPU ns before / after / Prost | paired Prost / after min median max | pairs at 3x")
    for (op, n, _), values in groups.items():
        ratios = [prost / after for _, after, prost in values]
        print(op, n, *(f"{median(col):.2f}" for col in zip(*values)), "|",
              *(f"{f(ratios):.3f}" for f in (min, median, max)), "|",
              sum(r >= 3 for r in ratios), "of", len(ratios))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    if parser.parse_args().run:
        for binary, expected in json.loads(Path("samples.json").read_text())["binaries"].items():
            if sha256(Path(binary).read_bytes()).hexdigest() != expected:
                raise ValueError(f"{binary} changed since the main capture")
        with Path("peers.json").open("x") as out:
            data = list(capture())
            json.dump(data, out, separators=(",", ":"))
            out.write("\n")
    else:
        data = json.loads((HERE / "peers.json").read_text())
    report(data)
