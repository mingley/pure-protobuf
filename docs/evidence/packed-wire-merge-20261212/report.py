"""Inspect the captured generated operations, or collect a fresh paired run."""
import argparse
import json
import os
from pathlib import Path
import random
import resource
from statistics import median
import subprocess

from operations import CASES, LARGE, args

LABELS = ["base", "trial", "control", "prost"]
HEAP = "glibc.malloc.mmap_threshold=16777216:glibc.malloc.trim_threshold=33554432"


def sample(label, case, count):
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    row = list(map(int, subprocess.check_output(args(label, case, count)).split(b",")))
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    if row[2:] != [0, 0, 0]:
        raise ValueError("unexpected counters in CPU sample")
    return [*row[:2], after.ru_minflt - before.ru_minflt, after.ru_majflt - before.ru_majflt]


FOLLOWUP = [
    ("fixed", action, n, runs)
    for n, runs in [(16, 1), (256, 1), (256, 8), (1250000, 2), (1250000, 8)]
    for action in (("size", "write") if n > 256 else ("parse", "write"))
]


def series(name):
    if name in ("followup", "repeat"):
        return FOLLOWUP, 16
    return (LARGE if name == "heap" else CASES + LARGE), 8


def updates(case, name):
    if name in ("followup", "repeat"):
        return {16: 96000, 256: 30000, 1250000: 12}[case[2]]
    return {16: 16000, 256: 5000, 4096: 512, 1250000: 4}[case[2]]


def capture(name):
    heap = name == "heap"
    if os.environ.get("GLIBC_TUNABLES", "") != (HEAP if heap else ""):
        raise ValueError("check allocator configuration")
    if any(k.startswith("MALLOC_") or k == "LD_PRELOAD" for k in os.environ):
        raise ValueError("remove allocator overrides")
    cpu = max(os.sched_getaffinity(0))
    os.sched_setaffinity(0, {cpu})
    cases, rounds = series(name)
    rows = {case: {label: [] for label in LABELS} for case in cases}
    rng = random.Random(1413)
    for i in range(rounds):
        order = LABELS if i % 8 < 4 else LABELS[::-1]
        start = i % 4
        for case in rng.sample(cases, len(cases)):
            for label in order[start:] + order[:start]:
                rows[case][label].append(sample(label, case, updates(case, name)))
    for case in cases:
        rows[case]["alloc"] = list(map(int, subprocess.check_output(
            args("prost", case, 1, "alloc")).split(b",")[2:]))
    out = Path(f"{name}.json")
    with out.open("x") as f:
        json.dump({"cpu": cpu, "heap": heap, "cases": [[*case, rows[case]] for case in cases]},
                  f, separators=(",", ":"))
        f.write("\n")


def profiles(folder):
    info = {}
    for name in ("base", "trial"):
        source = folder if name == "trial" or (folder / "base.json").exists() else folder.parent
        data = json.loads((source / f"{name}.json").read_text())
        for case, row in zip(CASES + LARGE, data, strict=True):
            if tuple(row[:4]) != case or len(row[4]) != 3 or min(row[4]) < 0:
                raise ValueError(row)
            if case in CASES:
                small, large = row[5]
                if small >= large:
                    raise ValueError(row)
                cost = (large - small) / 8
            else:
                cost = None
            info.setdefault(case, {})[name] = (cost, *row[4])
    return info


def report(folder, name):
    heap = name == "heap"
    data = json.loads((folder / f"{name}.json").read_text())
    cases, rounds = series(name)
    if data["heap"] != heap:
        raise ValueError("unexpected allocator")
    info = profiles(folder)
    at_goal = slower = noisy = 0
    print("case | Ir, calls, bytes, peak per operation (before, after, Prost) | median CPU ns, elapsed ns, process minor faults (before, after, Prost) | paired CPU and wall ratios (before/after, Prost/after, control/before)")
    for case, row in zip(cases, data["cases"], strict=True):
        samples = row[4]
        if tuple(row[:4]) != case or len(samples["alloc"]) != 3:
            raise ValueError(row)
        metrics = []
        for label in LABELS:
            batch = samples[label]
            if len(batch) != rounds or any(len(r) != 4 or min(r[:2]) <= 0 or min(r[2:]) < 0 for r in batch):
                raise ValueError((case, label))
            cpu, wall, faults, _ = map(median, zip(*batch))
            if label != "control":
                metrics.append((round(cpu / updates(case, name), 2), round(wall / updates(case, name), 2), faults))

        def ratio(a, b):
            return [median(x[j] / y[j] for x, y in zip(samples[a], samples[b]))
                    for j in (0, 1)]

        speed = ratio("prost", "trial")
        control = ratio("control", "base")
        at_goal += min(speed) >= 3
        slower += min(speed) < 1
        noisy += max(abs(x - 1) for x in control) > 0.02
        ratios = [ratio("base", "trial"), speed, control]
        print(*case, info[case]["base"], info[case]["trial"], (None, *samples["alloc"]),
              *metrics, *([round(x, 4) for x in pair] for pair in ratios))
    print(f"{len(cases)} cases, {rounds} pairs on CPU {data['cpu']}, "
          f"{at_goal} with both medians >=3x Prost, {slower} below parity on either clock, "
          f"{noisy} with a control median over 2% from 1")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", choices=["samples", "heap", "followup", "repeat"])
    parser.add_argument("--dir", type=Path, default=Path(__file__).resolve().parent)
    opts = parser.parse_args()
    if opts.capture:
        capture(opts.capture)
    else:
        for name in ["samples", "heap", "followup", "repeat"]:
            if name in ("followup", "repeat") and not (opts.dir / f"{name}.json").exists():
                continue
            print("default" if name == "samples" else name)
            report(opts.dir, name)
