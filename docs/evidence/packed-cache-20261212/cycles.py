"""Time a setter, two writes, a change and the next write on generated messages."""
import argparse
import itertools
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess

STAGES = ("set", "first", "repeat", "edit", "after")
CASES = list(itertools.product((16, 256), ("reuse", "owned")))
BATCH = 64
VERSIONS = ("base", "trial", "prost")


def run(version, case, batches, mode):
    build, peer = ("base", "prost") if version == "prost" else (version, "pbrs")
    cmd = [f"./{build}.cycle.{mode}", peer, str(case[0]), case[1], str(batches)]
    rows = [list(map(int, line.split(b","))) for line in subprocess.check_output(cmd).splitlines()]
    if len(rows) != len(STAGES) or any(len(t) != 4 or min(t) < 0 for t in rows):
        raise ValueError((cmd, rows))
    if mode == "alloc":
        return [t[2:] for t in rows]
    if any(t[2:] != [0, 0] or min(t[:2]) <= 0 for t in rows):
        raise ValueError((cmd, rows))
    return [t[:2] for t in rows]


def capture(baseline):
    if any(k.startswith("MALLOC_") or k in ("GLIBC_TUNABLES", "LD_PRELOAD") for k in os.environ):
        raise SystemExit("unset allocator overrides")
    labels = ("base", "prost") if baseline else VERSIONS
    rounds, batches = (6, 1500) if baseline else (12, 2400)
    results = {case: {label: [] for label in labels} for case in CASES}
    rng = random.Random(1407)
    for turn in range(rounds):
        index = turn % len(labels)
        for case in rng.sample(CASES, len(CASES)):
            for label in labels[index:] + labels[:index]:
                results[case][label].append(run(label, case, batches, "cpu"))
    return dict(rounds=rounds, batches=batches, cases=[
        dict(words=n, sink=sink, time=rows,
             allocations={label: run(label, (n, sink), 8, "alloc") for label in labels})
        for (n, sink), rows in results.items()
    ])


def stages(rows):
    # Add paired durations before computing medians. Keep the individual phases.
    return rows + [
        [x + y for x, y in zip(rows[i], rows[j])]
        for i, j in ((0, 1), (3, 4))
    ]


def report(data):
    rounds, batches = data["rounds"], data["batches"]
    versions = {(6, 1500): ("base", "prost"), (12, 2400): VERSIONS}[rounds, batches]
    print("words sink stage version CPU-ns wall-ns allocations bytes base/CPU base/wall slow-CPU-rounds",
          "Prost/CPU Prost/wall rounds-at-3x")
    for case, group in zip(CASES, data["cases"], strict=True):
        times, alloc = group["time"], group["allocations"]
        if (group["words"], group["sink"]) != case or set(times) != set(versions) or set(alloc) != set(times):
            raise ValueError(case)
        for v in versions:
            if len(times[v]) != rounds or len(alloc[v]) != len(STAGES):
                raise ValueError((case, v))
            for sample, floor in [(alloc[v], 0)] + [(row, 1) for row in times[v]]:
                if len(sample) != len(STAGES) or any(len(row) != 2 or min(row) < floor for row in sample):
                    raise ValueError(sample)
        times = {v: [stages(row) for row in times[v]] for v in versions}
        alloc = {v: stages(alloc[v]) for v in versions}
        for i, stage in enumerate((*STAGES, "set+first", "edit+after")):
            for v in versions:
                ns = [median(row[i][j] for row in times[v]) / (batches * BATCH) for j in (0, 1)]
                def ratios(label):
                    return [[a[i][j] / b[i][j] for a, b in zip(times[label], times[v])]
                            for j in (0, 1)]

                parent, prost = ratios("base"), ratios("prost")
                calls, size = [x / (8 * BATCH) for x in alloc[v][i]]
                print(*case, stage, v, *(f"{x:.2f}" for x in ns), f"{calls:g}", f"{size:g}",
                      *(f"{median(r):.3f}" for r in parent), sum(x < 1 for x in parent[0]),
                      *(f"{median(r):.3f}" for r in prost),
                      sum(min(cpu, wall) >= 3 for cpu, wall in zip(*prost)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--capture", choices=["baseline", "paired"])
    args = parser.parse_args()
    if args.capture:
        if args.path.exists():
            parser.error("use a new path")
        data = capture(args.capture == "baseline")
        with args.path.open("x") as output:
            json.dump(data, output, separators=(",", ":"))
            output.write("\n")
    report(json.loads(args.path.read_text()))
