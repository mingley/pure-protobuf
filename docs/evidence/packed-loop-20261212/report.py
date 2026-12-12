"""Time complete operations. Inspect saved data without rebuilding by default."""
import argparse
from itertools import product
import json
import os
from pathlib import Path
import random
import resource
from statistics import median
import subprocess

from direct import CASES, run

CYCLES = list(product(("built", "parsed", "edited"), ("reuse", "owned"),
                      (4096, 1250000), (1, 2, 8)))
LABELS = ("base", "trial", "control", "prost")
HEAP = "glibc.malloc.mmap_threshold=16777216:glibc.malloc.trim_threshold=33554432"


def updates(kind, case):
    words, runs = case[-2:]
    if kind == "append":
        return max(768, 6_000_000 // (words * runs))
    return 256 if words == 4096 else 4


def sample(kind, case, label, timing):
    peer = "prost" if label == "prost" else "pbrs"
    args = case if kind == "append" else (peer, *case)
    version = "trial" if label == "trial" else "base"
    mode = "cpu" if timing else "alloc"
    cmd = run(f"{version}.{kind}.{mode}", args, updates(kind, case) if timing else 1)
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    cpu, wall, *memory = map(int, subprocess.check_output(cmd).split(b","))
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    if not timing:
        return memory
    if memory != [0, 0, 0]:
        raise ValueError("counters active during timing")
    return [cpu, wall, after.ru_minflt - before.ru_minflt, after.ru_majflt - before.ru_majflt]


def capture(output, heap):
    if any(k.startswith("MALLOC_") or k == "LD_PRELOAD" for k in os.environ):
        raise SystemExit("remove allocator overrides")
    if os.environ.get("GLIBC_TUNABLES", "") != (HEAP if heap else ""):
        raise SystemExit("check GLIBC_TUNABLES")
    rng = random.Random(1412)
    data = {"heap": heap}
    for kind, cases, labels in (("append", CASES, LABELS[:3]), ("cycle", CYCLES, LABELS)):
        rows = {case: {key: [] for key in labels} for case in cases}
        # Balance positions with rotations in both directions.
        for i in range(2 * len(labels)):
            seq = labels if i < len(labels) else labels[::-1]
            start = i % len(seq)
            for case in rng.sample(cases, len(cases)):
                for label in seq[start:] + seq[:start]:
                    rows[case][label].append(sample(kind, case, label, True))
        data[kind] = [[*case, rows[case]] for case in cases]
    data["memory"] = [[*case, *(sample("cycle", case, label, False)
                                for label in ("base", "trial", "prost"))] for case in CYCLES]
    with output.open("x") as f:
        json.dump(data, f, separators=(",", ":"))
        f.write("\n")


def profile(directory):
    def load(label):
        rows = json.loads((directory / f"{label}.json").read_text())
        for case, row in zip(CASES, rows, strict=True):
            if tuple(row[:4]) != case or len(row) != 9 or row[5] <= row[4] or min(row[6:]) <= 0:
                raise ValueError(row)
            yield [(row[5] - row[4]) / 8, *row[6:]]
    print("case | instructions, calls, requested, peak (before, after) | change in instructions")
    for case, a, b in zip(CASES, load("base"), load("trial"), strict=True):
        print(*case, a, b, f"{100 * (b[0] / a[0] - 1):+.2f}%")


def report(output, heap):
    data = json.loads(output.read_text())
    if data["heap"] != heap:
        raise ValueError("allocator setting")
    print(output.name, "case | medians per peer (CPU ns, elapsed ns, process minor faults)"
          " | median paired CPU, elapsed ratios vs trial | control/base")
    totals = {}
    for kind, cases, labels in (("append", CASES, LABELS[:3]), ("cycle", CYCLES, LABELS)):
        print(kind, "medians in order", *labels)
        for case, row in zip(cases, data[kind], strict=True):
            *key, samples = row
            if tuple(key) != case or tuple(samples) != labels:
                raise ValueError(row)
            n = updates(kind, case)
            medians = []
            for label, batch in samples.items():
                if len(batch) != 2 * len(labels) or any(
                    len(s) != 4 or min(s[:2]) <= 0 or s[2] < 0 or s[3] != 0 for s in batch
                ):
                    raise ValueError((label, case))
                cpu, wall, faults, _ = map(median, zip(*batch))
                medians.append((round(cpu / n, 2), round(wall / n, 2), faults))

            def ratio(a, b):
                return [median(x[j] / y[j] for x, y in zip(samples[a], samples[b]))
                        for j in (0, 1)]

            ref = "prost" if kind == "cycle" else "base"
            result = ratio(ref, "trial")
            control = ratio("control", "base")
            print(*case, *medians, [round(r, 4) for r in result], [round(r, 4) for r in control])
            if kind == "cycle":
                totals.setdefault(case[2], []).append((min(result), max(abs(r - 1) for r in control)))
    for words, pairs in totals.items():
        print(words, "words,", len(pairs), "cases,", sum(r >= 3 for r, _ in pairs),
              "at 3x on both clocks,", sum(r < 1 for r, _ in pairs), "below 1x on either,",
              sum(noise > 0.02 for _, noise in pairs), "same-binary controls outside 2%")
    print("requests, bytes requested, peak above starting live (base, trial, Prost)")
    for case, row in zip(CYCLES, data["memory"], strict=True):
        if (tuple(row[:4]) != case or len(row) != 7 or row[4] != row[5]
                or any(len(m) != 3 or min(m) <= 0 or m[2] > m[1] for m in row[4:])):
            raise ValueError(row)
        print(*row)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("--capture", choices=["samples", "heap"])
    args = parser.parse_args()
    if args.capture:
        capture(args.directory / f"{args.capture}.json", args.capture == "heap")
    else:
        profile(args.directory)
        for name in ["samples", "heap"]:
            report(args.directory / f"{name}.json", name == "heap")
