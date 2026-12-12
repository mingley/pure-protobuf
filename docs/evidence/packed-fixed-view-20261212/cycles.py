"""Exercise independent 1/2/8-write loops with owned and reusable outputs."""
import argparse
from itertools import product
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "packed-wire-merge-20261212"))
from report import HEAP, LABELS, args, sample, updates


def cases(sizes):
    return list(product(("built", "parsed", "edited"), ("reuse", "owned"), sizes, (1, 2, 8)))


SMALL = cases([16, 256])
LARGE = cases([4096, 1250000])


def profile(label):
    rows = []
    for case in SMALL + LARGE:
        raw = subprocess.check_output(args(label, case, 1, "alloc"))
        memory = list(map(int, raw.split(b",")[2:]))
        costs = []
        if case in SMALL and label != "prost":
            for n in (8, 16):
                trace = Path("cycle.cg")
                subprocess.run(["valgrind", "--quiet", "--tool=callgrind",
                                f"--callgrind-out-file={trace}", *args(label, case, n)],
                               check=True, stdout=subprocess.DEVNULL)
                total, = (line for line in trace.read_text().splitlines() if line.startswith("summary:"))
                costs.append(int(total.split()[1]))
        rows.append([*case, memory, costs])
    with Path(f"{label}.json").open("x") as out:
        json.dump(rows, out)
        out.write("\n")


def capture(name):
    heap = name == "heap"
    if os.environ.get("GLIBC_TUNABLES", "") != (HEAP if heap else ""):
        raise ValueError("check allocator configuration")
    if any(k.startswith("MALLOC_") or k == "LD_PRELOAD" for k in os.environ):
        raise ValueError("remove allocator overrides")
    cpu = max(os.sched_getaffinity(0))
    os.sched_setaffinity(0, {cpu})
    matrix = LARGE if heap else SMALL + LARGE
    rows = {case: {label: [] for label in LABELS} for case in matrix}
    rng = random.Random(1414)
    for i in range(8):
        order = LABELS if i < 4 else LABELS[::-1]
        start = i % 4
        for case in rng.sample(matrix, len(matrix)):
            for label in order[start:] + order[:start]:
                rows[case][label].append(sample(label, case, updates(case, name)))
    with Path(f"{name}.json").open("x") as out:
        json.dump({"cpu": cpu, "heap": heap, "cases": [[*case, rows[case]] for case in matrix]},
                  out, separators=(",", ":"))
        out.write("\n")


def inspect(folder):
    memory = {}
    for label in ("base", "trial", "prost"):
        data = json.loads((folder / f"{label}.json").read_text())
        for case, row in zip(SMALL + LARGE, data, strict=True):
            if tuple(row[:4]) != case or len(row[4]) != 3 or min(row[4]) < 0:
                raise ValueError(row)
            ir = None
            if case in SMALL and label != "prost":
                start, end = row[5]
                ir = (end - start) / 8
                if ir <= 0:
                    raise ValueError(row)
            memory.setdefault(case, {})[label] = (ir, *row[4])
    return memory


def report(folder):
    info = inspect(folder)
    print("case | Ir, calls, bytes, peak before, after, Prost | median CPU ns, elapsed ns, minor faults per child | paired CPU and elapsed before/after, Prost/after, control/before")
    for name in ("samples", "heap"):
        data = json.loads((folder / f"{name}.json").read_text())
        if data["heap"] != (name == "heap"):
            raise ValueError(name)
        matrix = LARGE if data["heap"] else SMALL + LARGE
        print(name, "CPU", data["cpu"])
        summary = {}
        for case, row in zip(matrix, data["cases"], strict=True):
            samples = row[4]
            if tuple(row[:4]) != case or set(samples) != set(LABELS):
                raise ValueError(row)
            metrics = []
            n = updates(case, name)
            for label in LABELS:
                batch = samples[label]
                if len(batch) != 8 or any(len(r) != 4 or min(r[:2]) <= 0 or min(r[2:]) < 0 for r in batch):
                    raise ValueError((case, label))
                cpu, elapsed, faults, _ = map(median, zip(*batch))
                if label != "control":
                    metrics.append((round(cpu / n, 2), round(elapsed / n, 2), faults))

            def ratio(a, b):
                return [median(x[j] / y[j] for x, y in zip(samples[a], samples[b])) for j in (0, 1)]

            gain = ratio("base", "trial")
            speed = ratio("prost", "trial")
            control = ratio("control", "base")
            summary.setdefault(case[2], []).append((min(speed), min(gain), max(abs(x - 1) for x in control)))
            print(*case, *info[case].values(), *metrics,
                  *([round(x, 4) for x in pair] for pair in (gain, speed, control)))
        for n, rows in summary.items():
            print(n, "words,", len(rows), "cases,", sum(x >= 3 for x, _, _ in rows), ">=3x Prost,",
                  sum(x < 1 for x, _, _ in rows), "below parity,", sum(x < 0.98 for _, x, _ in rows),
                  "below 0.98x base,", sum(x > 0.02 for _, _, x in rows), "noisy controls")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--profile", choices=["base", "trial", "prost"])
    group.add_argument("--capture", choices=["samples", "heap"])
    group.add_argument("--dir", type=Path, default=Path(__file__).parent / "cycle")
    opts = parser.parse_args()
    if opts.profile:
        profile(opts.profile)
    elif opts.capture:
        capture(opts.capture)
    else:
        report(opts.dir)
