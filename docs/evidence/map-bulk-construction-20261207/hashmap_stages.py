#!/usr/bin/env python3
"""Report or repeat the generated HashMap ownership comparison on Linux."""
import argparse
import csv
import gzip
import os
from pathlib import Path
from statistics import median
import subprocess

HERE = Path(__file__).resolve().parent
CASES = [
    (0, 8, 8, 4096, 32), (1, 8, 8, 4096, 32), (8, 8, 8, 1536, 16),
    (64, 8, 8, 512, 8), (512, 8, 8, 256, 8), (512, 96, 8, 256, 8),
    (512, 96, 96, 256, 8), (64, 23, 23, 512, 8), (64, 24, 24, 512, 8),
    (64, 115, 8, 512, 8), (64, 116, 8, 512, 8), (64, 127, 127, 512, 8),
    (64, 128, 128, 512, 8), (8, 8192, 8192, 64, 4),
]
HEADER = ("build mode n key value block repeats batch route stage ns allocations "
          "request_bytes wire_bytes").split()
STAGES = ["input-clone", "convert", "set", "size", "out-alloc", "write", "drop-msg", "drop-out"]
ROUTES = ["pbrs", "prost", "pbrs-borrow"]


def capture(work, cpu, builds):
    output = work / ("raw-" + "-".join(builds) + ".csv")
    with output.open("x", newline="") as dest:
        writer = csv.writer(dest)
        writer.writerow(HEADER)
        for n, key, value, repeats, batch in CASES:
            for mode, blocks in [("counts", 1), ("time", 6)]:
                operations = repeats if mode == "time" else batch * 2
                for block in range(blocks):
                    for build in builds[::1 if block % 2 == 0 else -1]:
                        command = ["taskset", "-c", str(cpu), work / "bin" / f"{build}-{mode}",
                                   *map(str, (n, key, value, operations, block, batch))]
                        data = subprocess.check_output(command, text=True)
                        for row in csv.reader(data.splitlines()):
                            writer.writerow([build, mode, n, key, value, block, operations, batch, *row])
            dest.flush()
    print(output)


def report(path, show_stages):
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", newline="") as source:
        rows = list(csv.DictReader(source))
    results = {}
    for row in rows:
        build, route, step, mode = (row[k] for k in ["build", "route", "stage", "mode"])
        case = tuple(int(row[k]) for k in ["n", "key", "value"])
        repeats = int(row["repeats"])
        fields = ["ns", "allocations", "request_bytes", "wire_bytes"]
        results.setdefault((build, case, route, step, mode), []).append(
            [int(row[k]) / repeats for k in fields])
    print("build n key value route stage median_cpu_ns alloc_calls requested_bytes wire_bytes")
    for build in dict.fromkeys(row["build"] for row in rows):
        for n, key, value, _, _ in CASES:
            case = (n, key, value)
            wire_sizes = set()
            for route in ROUTES:
                base = (build, case, route)
                complete = results[(*base, "public", "counts")][0]
                for column in [1, 2]:
                    stage_total = sum(results[(*base, stage, "counts")][0][column] for stage in STAGES)
                    if complete[column] != stage_total:
                        raise ValueError(f"{base}: allocator phase sum does not match the public operation")
                stages = ["public"] + (["already-owned"] if route != "pbrs-borrow" else [])
                if show_stages:
                    stages += STAGES
                for stage in stages:
                    times = results[(*base, stage, "time")]
                    counts = results[(*base, stage, "counts")]
                    if len(times) != 6 or len(counts) != 1:
                        raise ValueError(f"incomplete capture for {base}, {stage}")
                    wire_sizes.update(row[3] for row in times + counts)
                    ns = median(row[0] for row in times)
                    print(build, *case, route, stage, f"{ns:.2f}", *map(int, counts[0][1:]))
            if len(wire_sizes) != 1:
                raise ValueError(f"wire sizes differ in {case}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--measure", type=Path, help="directory containing the rebuilt bin/ executables")
    parser.add_argument("--cpu", type=int, default=min(os.sched_getaffinity(0)))
    parser.add_argument("--build", nargs="+", default=["stage"], help="binary prefixes for a fresh capture")
    parser.add_argument("--file", type=Path, default=HERE / "hashmap-stages.csv.gz")
    parser.add_argument("--stages", action="store_true", help="include the eight timed phases")
    args = parser.parse_args()
    if args.measure:
        capture(args.measure.resolve(), args.cpu, args.build)
    else:
        report(args.file, args.stages)


if __name__ == "__main__":
    main()
