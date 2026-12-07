#!/usr/bin/env python3
"""Time fresh generated consumers and run the matching allocation binaries."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import random
import subprocess

CASES = [(1, 1, 7), (1, 1, 96), (8, 8, 96), (64, 64, 96),
         (8, 64, 96), (8, 64, 7), (1, 1, 32768)]
COMMON = ("proto", "tree-proto", "borrowed", "tree-borrowed", "prost")
ROUTES = [(variant, route) for variant in ("base", "after") for route in COMMON]
ROUTES.extend(("string", route) for route in ("string", "tree-string", "prost"))
COLUMNS = ("mode", "block", "tag", "route", "unique", "inserts", "width",
           "iterations", "cpu_ns", "wire_bytes", "calls", "requested_bytes")


def cpu_stat():
    return {k: int(v) for k, v in (x.split() for x in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())}


def run(binary, route, case, iterations):
    result = subprocess.check_output([binary, route, *map(str, case), str(iterations)], text=True)
    return [int(field) for field in result.strip().split(",")]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin", type=Path)
    parser.add_argument("cpu", type=int)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    os.sched_setaffinity(0, {args.cpu})
    files = {f"{tag}-{mode}": args.bin.resolve() / f"{tag}-{mode}"
             for tag in ("base", "after", "string") for mode in ("time", "counts")}
    model = next(line.split(":", 1)[1].strip() for line in
                 Path("/proc/cpuinfo").read_text().splitlines() if line.startswith("model name"))
    environment = {"cpu": args.cpu, "kernel": os.uname().release, "cpu_model": model,
                   "throttling_before": cpu_stat(),
                   "hashes": {name: hashlib.sha256(binary.read_bytes()).hexdigest()
                              for name, binary in files.items()}}
    iterations = {}
    for case in CASES:
        elapsed = run(files["base-time"], "proto", case, 400)[0]
        iterations[case] = max(30, min(200000, round(18000000 * 400 / elapsed)))
    with args.output.open("x") as output:
        writer = csv.writer(output)
        writer.writerow(COLUMNS)
        for mode, blocks in [("time", 6), ("counts", 2)]:
            for block in range(blocks):
                workloads = CASES.copy()
                random.Random(95632 + block).shuffle(workloads)
                for case in workloads:
                    routes = ROUTES.copy()
                    random.Random(311793 + block + sum(case)).shuffle(routes)
                    count = iterations[case] if mode == "time" else 4 * (block + 1)
                    for tag, route in routes:
                        result = run(files[f"{tag}-{mode}"], route, case, count)
                        writer.writerow([mode, block + 1, tag, route, *case, count, *result])
                        output.flush()
    environment["throttling_after"] = cpu_stat()
    args.output.with_suffix(".json").write_text(json.dumps(environment, indent=2) + "\n")


if __name__ == "__main__":
    main()
