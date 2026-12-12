"""Paired replacement and encode timings, then a separate retained-memory check."""
import argparse
import itertools
import json
from pathlib import Path
import random
from statistics import median
import subprocess

LABELS = ("base", "trial", "prost")
CASES = list(itertools.product(("copy", "move", "refill"), (16, 256)))
SIZES = (4096, 1250000)
ROUNDS = 12
BATCHES = 2400
BATCH = 64


def run(label, case, batches):
    version, peer = ("base", "prost") if label == "prost" else (label, "pbrs")
    mode = "cpu" if batches else "alloc"
    cmd = [f"./{version}.replace.{mode}", peer, case[0], str(case[1]), str(batches)]
    rows = [list(map(int, line.split(b","))) for line in subprocess.check_output(cmd).splitlines()]
    if batches:
        row, = rows
        return row
    return rows


def collect():
    times = {case: {label: [] for label in LABELS} for case in CASES}
    rng = random.Random(1408)
    for i in range(ROUNDS):
        k = i % len(LABELS)
        for case in rng.sample(CASES, len(CASES)):
            for label in LABELS[k:] + LABELS[:k]:
                times[case][label].append(run(label, case, BATCHES))
    retained = [
        dict(case=case, data={label: run(label, case, 0) for label in LABELS})
        for case in itertools.product(("copy", "refill"), SIZES)
    ]
    return dict(rounds=ROUNDS, batches=BATCHES, batch=BATCH, retained=retained,
                timing=[dict(case=k, data=v) for k, v in times.items()])


def report(d):
    if (d["rounds"], d["batches"], d["batch"]) != (ROUNDS, BATCHES, BATCH):
        raise ValueError("unexpected schedule")
    print("operation words build CPU-ns wall-ns base/CPU base/wall CPU-losses Prost/CPU Prost/wall at-3x")
    for case, sample in zip(CASES, d["timing"], strict=True):
        times = sample["data"]
        if tuple(sample["case"]) != case or set(times) != set(LABELS):
            raise ValueError(case)
        for rows in times.values():
            if len(rows) != ROUNDS or any(len(row) != 2 or min(row) <= 0 for row in rows):
                raise ValueError(rows)
        for label, rows in times.items():
            def ratios(peer):
                return [[a[j] / b[j] for a, b in zip(times[peer], rows)] for j in (0, 1)]

            base, prost = ratios("base"), ratios("prost")
            ns = [median(x) / (BATCH * BATCHES) for x in zip(*rows)]
            print(*case, label, *(f"{x:.2f}" for x in ns),
                  *(f"{median(x):.3f}" for x in base), sum(x < 1 for x in base[0]),
                  *(f"{median(x):.3f}" for x in prost), sum(min(x) >= 3 for x in zip(*prost)))
    print("operation initial-words build [words,live-after-change,live-after-encode]")
    for case, sample in zip(itertools.product(("copy", "refill"), SIZES), d["retained"], strict=True):
        if tuple(sample["case"]) != case or set(sample["data"]) != set(LABELS):
            raise ValueError(case)
        for label, rows in sample["data"].items():
            if [r[0] for r in rows] != [case[1], 16, 0, 16] or any(
                    len(r) != 3 or r[1] < r[0] * 4 or r[2] < r[1] for r in rows):
                raise ValueError(rows)
            print(*case, label, *rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--capture", action="store_true")
    args = parser.parse_args()
    if args.capture:
        if args.path.exists():
            parser.error("use a new path")
        raw = collect()
        with args.path.open("x") as out:
            json.dump(raw, out, separators=(",", ":"))
            out.write("\n")
    report(json.loads(args.path.read_text()))
