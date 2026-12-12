"""Collect paired processes or check and summarize an existing PK-14b capture."""
import argparse
import csv
import itertools
import json
import os
from pathlib import Path
import random
import resource
from statistics import median
import subprocess

PEERS = ("pbrs", "prost")
HEAP = "glibc.malloc.mmap_threshold=16777216:glibc.malloc.trim_threshold=33554432"
CASES = [(n, source, phase, sink)
         for n, source, phase, sink in itertools.product(
             (250_000, 1_250_000, 262_144, 1_310_720),
             ("built", "parsed"), ("fresh", "first", "repeat"), ("owned", "reuse"))
         if source == "built" or phase != "fresh"]
HEADER = ["allocator", "values", "input", "pass", "output", "round", "peer", "writes",
          "cpu_ns", "wall_ns", "process_minor_faults", "allocs", "bytes"]


def order(heap):
    rng = random.Random(1402)
    cases = [case for case in CASES if not heap or case[0] in (250_000, 1_250_000)]
    for i in range(9):
        rng.shuffle(cases)
        for case in cases:
            n, *_ = case
            # One allocation pass, then eight paired CPU passes with balanced order.
            writes = ((10 if i == 0 else 40) * 1024**2) // (4 * n)
            for peer in PEERS if i % 2 else PEERS[::-1]:
                yield ("heap" if heap else "default"), *case, i, peer, writes


def capture(path, heap):
    if any(k.startswith("MALLOC_") or k in ("GLIBC_TUNABLES", "LD_PRELOAD") for k in os.environ):
        raise SystemExit("run without malloc overrides or preload")
    env = os.environ.copy()
    if heap:
        if not os.confstr("CS_GNU_LIBC_VERSION").startswith("glibc "):
            raise SystemExit("heap control requires glibc")
        env["GLIBC_TUNABLES"] = HEAP
    with path.open("x", newline="") as file:
        writer = csv.writer(file, lineterminator="\n")
        writer.writerow(HEADER)
        for key in order(heap):
            _, n, source, phase, output, i, peer, writes = key
            cmd = ["./fixed.cpu" if i else "./fixed.alloc", peer, source, phase,
                   output, str(n), str(writes)]
            before = resource.getrusage(resource.RUSAGE_CHILDREN).ru_minflt
            raw = subprocess.check_output(cmd, env=env)
            faults = resource.getrusage(resource.RUSAGE_CHILDREN).ru_minflt - before
            cpu, wall, calls, size = map(int, raw.split(b","))
            if i and (calls or size):
                raise ValueError("allocations enabled during timing")
            writer.writerow([*key, cpu if i else "", wall if i else "", faults if i else "",
                             "" if i else calls, "" if i else size])


def summarize(path, heap, as_json):
    data = {}
    with path.open(newline="") as file:
        reader = csv.reader(file)
        if next(reader) != HEADER:
            raise ValueError("wrong header")
        for row, key in zip(reader, order(heap), strict=True):
            if row[:8] != list(map(str, key)) or len(row) != len(HEADER):
                raise ValueError(f"expected {key}, found {row}")
            _, *case, i, peer, writes = key
            if i:
                cpu, wall, faults = map(int, row[8:11])
                if min(cpu, wall) <= 0 or faults < 0 or row[11:] != ["", ""]:
                    raise ValueError(row)
                result = cpu / writes / 1000, wall / writes / 1000, faults
            else:
                calls, size = map(int, row[11:])
                if min(calls, size) < 0 or row[8:11] != [""] * 3 or calls % writes or size % writes:
                    raise ValueError(row)
                result = calls // writes, size // writes
            data[tuple(case), peer, i] = result

    rows = []
    for case in CASES:
        if (case, PEERS[0], 0) not in data:
            continue
        report = dict(zip(HEADER[1:5], case))
        times, ratios = [], []
        for col, name in enumerate(("cpu_us", "wall_us", "process_minor_faults")):
            p, r = [[data[case, peer, i][col] for i in range(1, 9)] for peer in PEERS]
            times.append(f"{median(p):.1f}/{median(r):.1f}")
            report[name] = {"pbrs": median(p), "prost": median(r)}
            if col != 2:
                ratio = [y / x for x, y in zip(p, r)]
                report[name]["median_prost_over_pbrs"] = median(ratio)
                report[name]["pairs_ge_3x"] = sum(x >= 3 for x in ratio)
                ratios.append(f"{median(ratio):.2f}")
        allocations = []
        for col, name in enumerate(("allocs", "bytes")):
            report[name] = {peer: data[case, peer, 0][col] for peer in PEERS}
            allocations.append("/".join(map(str, report[name].values())))
        rows.append(report)
        if not as_json:
            if len(rows) == 1:
                print("values source pass sink | CPU us P/R | wall us P/R | process faults P/R | R/P CPU wall | calls P/R | bytes P/R")
            print(*case, "|", " | ".join(times), "|", *ratios, "|", " | ".join(allocations))
    if as_json:
        print(json.dumps(dict(tier="dev-loop", allocator=HEAP if heap else "default",
                              pairs=8, results=rows), indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv", type=Path)
    parser.add_argument("--run", action="store_true")
    parser.add_argument("--heap", action="store_true")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()
    if args.run:
        capture(args.csv, args.heap)
    summarize(args.csv, args.heap, args.json)
