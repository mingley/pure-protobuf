"""Capture or replay sizing, writes and a same-binary control on Linux."""
import argparse
import itertools
import os
import json
from pathlib import Path
from statistics import median
import random
import subprocess
import sys

LABELS = ("base", "trial", "prost", "control")
ROUNDS = 8
# Processes perform this many updates after one discarded update.
BATCHES = {4096: 256, 1250000: 4}
CASES = list(itertools.product(BATCHES, ("built", "parsed", "edited"),
                               ("reuse", "owned"), ("size", "direct")))


def run(case, label, timing, *, single=False):
    words, source, sink, mode = case
    build = "trial" if label == "trial" else "base"
    peer = "prost" if label == "prost" else "pbrs"
    binary = build + (".cpu" if timing else ".alloc")
    cmd = [f"./{binary}", peer, source, sink, mode, str(words),
           str(BATCHES[words] if timing and not single else 1)]
    rows = [list(map(int, row.split(b","))) for row in subprocess.check_output(cmd).splitlines()]
    if len(rows) != 5 or any(len(row) != 4 for row in rows):
        raise ValueError(cmd)
    if timing and any(row[2:] != [0, 0] for row in rows):
        raise ValueError("allocation counters in timing executable")
    return [row[:2] if timing else row[2:] for row in rows]


def baseline(file, fresh):
    # Before patching, one update after warm-up locates the initial allocation.
    keys = list(itertools.product(("pbrs", "prost"), ("built", "parsed", "edited")))
    if fresh:
        data = {}
        for label, source in keys:
            case = (1250000, source, "reuse", "size")
            times = run(case, label, True, single=True)
            calls = run(case, label, False)
            data[f"{label}.{source}"] = [t + c for t, c in zip(times, calls, strict=True)]
        with file.open("x") as f:
            json.dump(data, f, indent=1)
            f.write("\n")
    data = json.loads(file.read_text())
    if set(data) != {f"{label}.{source}" for label, source in keys}:
        raise ValueError("baseline cases")
    for name, rows in data.items():
        if len(rows) != 5 or any(len(r) != 4 or min(r[:2]) <= 0 or min(r[2:]) < 0 for r in rows):
            raise ValueError(name)
        print(name, "requested bytes across five phases", *(r[3] for r in rows))


def capture():
    if any(k.startswith("MALLOC_") or k == "LD_PRELOAD" for k in os.environ):
        raise SystemExit("remove allocator overrides and preload")
    rng = random.Random(1411)
    cells = {case: {label: [] for label in LABELS} for case in CASES}
    for i in range(ROUNDS):
        for case in rng.sample(CASES, len(CASES)):
            # Reverse the order for the second cycle to balance neighbors.
            labels = LABELS if i < 4 else LABELS[::-1]
            k = i % len(labels)
            for label in labels[k:] + labels[:k]:
                cells[case][label].append(run(case, label, True))
    data = []
    for case, timings in cells.items():
        alloc = {label: run(case, label, False) for label in LABELS[:-1]}
        data.append(dict(case=case, timings=timings, alloc=alloc))
    return dict(batches=BATCHES, rounds=ROUNDS, rows=data)


def check(data):
    if data["rounds"] != ROUNDS or data["batches"] != {str(k): v for k, v in BATCHES.items()}:
        raise ValueError("unexpected schedule")
    for case, row in zip(CASES, data["rows"], strict=True):
        if tuple(row["case"]) != case:
            raise ValueError(case)
        for metric, labels in (("timings", LABELS), ("alloc", LABELS[:-1])):
            if set(row[metric]) != set(labels):
                raise ValueError(case)
            for label in labels:
                samples = row[metric][label]
                if metric == "alloc":
                    samples = [samples]
                elif len(samples) != ROUNDS:
                    raise ValueError(case)
                for sample in samples:
                    if len(sample) != 5:
                        raise ValueError(case)
                    for i, pair in enumerate(sample):
                        if len(pair) != 2 or any(type(v) is not int or v < 0 for v in pair):
                            raise ValueError(case)
                        if case[-1] == "direct" and i not in (0, 2):
                            if pair != [0, 0]:
                                raise ValueError(case)
                        elif metric == "timings" and min(pair) == 0:
                            raise ValueError(case)


def stages(mode):
    yield "prepare", (0,)
    if mode == "direct":
        yield "write", (2,)
        yield "total1", (0, 2)
        return
    yield "size", (1,)
    yield "write", (2,)
    yield "repeat", (3,)
    for n, stop in ((1, 3), (2, 4), (8, 5)):
        yield f"preflight{n}", range(1, stop)
        yield f"total{n}", range(stop)


def ratios(times, a, b):
    return [x / y for x, y in zip(times[a], times[b], strict=True)]


def report(data):
    check(data)
    totals = {n: [] for n in BATCHES}
    print("words input sink mode stage | CPU us base/trial/Prost | paired Prost/base CPU wall | "
          "Prost/trial CPU wall | base/trial CPU wall | base/control CPU wall | "
          "base/trial/Prost requests:bytes")
    for row in data["rows"]:
        case = row["case"]
        scale = BATCHES[case[0]] * 1000
        for stage, idx in stages(case[-1]):
            def values(j):
                return {k: [sum(r[i][j] for i in idx) for r in rows]
                        for k, rows in row["timings"].items()}

            cpu, wall = values(0), values(1)
            us = [f"{median(cpu[k]) / scale:.3f}" for k in LABELS[:-1]]
            comparisons = []
            for a, b in (("prost", "base"), ("prost", "trial"),
                         ("base", "trial"), ("base", "control")):
                comparisons.extend(f"{median(ratios(v, a, b)):.3f}" for v in (cpu, wall))
            counts = [":".join(str(sum(row["alloc"][k][i][j] for i in idx)) for j in (0, 1))
                      for k in LABELS[:-1]]
            print(*case, stage, *us, *comparisons, *counts)
            if case[-1] == "size" and stage.startswith("total"):
                totals[case[0]].append((cpu, wall))
    for n, groups in totals.items():
        print(n, "words, totals including input preparation and explicit size")
        for label in ("base", "trial"):
            hits = sum(all(median(ratios(clock, "prost", label)) >= 3 for clock in group)
                       for group in groups)
            print(label, "at 3x on both clocks", hits, "of", len(groups))
        control = [median(ratios(cpu, "base", "control")) for cpu, _ in groups]
        print(f"Identical CPU ratios {min(control):.3f} to {max(control):.3f}")
        for j, metric in enumerate(("CPU", "wall")):
            losses = sum(median(ratios(g[j], "base", "trial")) < 1 / 1.02 for g in groups)
            print(metric, "trial losses over 2%", losses, "of", len(groups))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file", type=Path)
    parser.add_argument("--capture", action="store_true")
    parser.add_argument("--baseline", action="store_true")
    args = parser.parse_args()
    if args.baseline:
        baseline(args.file, args.capture)
        sys.exit(0)
    if args.capture:
        if args.file.exists():
            parser.error("choose a new file")
        data = capture()
        with args.file.open("x") as f:
            json.dump(data, f, separators=(",", ":"))
            f.write("\n")
    report(json.loads(args.file.read_text()))
