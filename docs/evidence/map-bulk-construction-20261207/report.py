#!/usr/bin/env python3
"""Audit the stored measurements and print per-case CPU, allocation and instruction counts."""
import argparse
from collections import defaultdict
import csv
import gzip
import hashlib
import io
import json
from pathlib import Path
from statistics import median

HERE = Path(__file__).resolve().parent
PINS = json.loads((HERE / "host.json").read_text())


def rows(name):
    data = gzip.decompress((HERE / (name + ".gz")).read_bytes())
    if hashlib.sha256(data).hexdigest() != PINS["observations_sha256"][name]:
        raise ValueError(f"{name}: checksum mismatch")
    return list(csv.DictReader(io.StringIO(data.decode())))


def samples(name, expected, case_cols, route_cols, size_col, time_col, calls_col, bytes_col):
    timed, counts = defaultdict(dict), defaultdict(dict)
    lengths, iterations = defaultdict(set), defaultdict(set)
    for row in rows(name):
        case = tuple(row[c] for c in case_cols)
        key = case + tuple(row[c] for c in route_cols)
        n, block = int(row["iterations"]), int(row["block"])
        size, rem = divmod(int(row[size_col]), n)
        if rem or size <= 0:
            raise ValueError(f"{name}: invalid output size for {key}")
        lengths[case].add(size)
        if row["mode"] == "time":
            if block in timed[key] or int(row[calls_col]) or int(row[bytes_col]):
                raise ValueError(f"{name}: invalid timing sample for {key}")
            iterations[case].add(n)
            timed[key][block] = int(row[time_col]) / n
        elif row["mode"] == "counts":
            calls, a = divmod(int(row[calls_col]), n)
            requested, b = divmod(int(row[bytes_col]), n)
            if n != block * 4 or block in counts[key] or a or b:
                raise ValueError(f"{name}: invalid allocation sample for {key}")
            counts[key][block] = (calls, requested)
        else:
            raise ValueError(f"{name}: unrecognized mode")
    if len(timed) != expected or set(timed) != set(counts):
        raise ValueError(f"{name}: incorrect fixture/route grid")
    for case in lengths:
        if len(lengths[case]) != 1 or len(iterations[case]) != 1:
            raise ValueError(f"{name}: unmatched size or iterations at {case}")
    for key, blocks in timed.items():
        if set(blocks) != set(range(1, 7)) or set(counts[key]) != {1, 2}:
            raise ValueError(f"{name}: missing blocks for {key}")
        if counts[key][1] != counts[key][2]:
            raise ValueError(f"{name}: allocation observations disagree for {key}")
    return {key: (median(timed[key].values()), *counts[key][1]) for key in timed}


def instructions(raw):
    values = defaultdict(dict)
    for row in rows(raw):
        key = (row["shape"], int(row["size"]), int(row["round"]), row["tag"], row["api"])
        n = int(row["n"])
        if n in values[key] or int(row["Ir"]) <= 0:
            raise ValueError(f"{raw}: invalid instruction sample at {key}")
        values[key][n] = int(row["Ir"])
    result = {}
    for key, observed in values.items():
        n, two_n = sorted(observed)
        if n * 2 != two_n:
            raise ValueError(f"{raw}: expected N and 2N at {key}")
        result[key] = (observed[two_n] - observed[n]) / n
    return result


def display(records):
    for key, (time, calls, requested) in records.items():
        print(*key, f"{time:.1f}", calls, requested)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--trials", action="store_true", help="display all private-variant CPU/allocation rows")
    args = parser.parse_args()
    adoption = samples("adoption.csv", 88, ("kind", "n", "width"), ("route",),
                       "wire_bytes", "cpu_ns", "allocs", "requested")
    print("input unique key_bytes route CPU_ns allocations requested_bytes")
    display(adoption)
    shipping = samples("shipping-hash.csv", 24, ("n", "width"), ("route",),
                       "wire_bytes", "cpu_ns", "allocs", "requested")
    if args.trials:
        print("shipping HashMap handoff")
        display(shipping)
    for name in ("cpu-alloc.csv", "refined-cpu-alloc.csv"):
        data = samples(name, 150, ("case", "count"), ("tag", "api"),
                       "wire_bytes", "process_ns", "calls", "requested")
        if args.trials:
            print(name)
            display(data)
    original = instructions("window-instructions.csv")
    refined = instructions("refined-window-instructions.csv")
    if len(original) != 96 or len(refined) != 32:
        raise ValueError("incomplete instruction grid")
    largest = 0.0
    for (shape, n, block, tag, api), value in original.items():
        if tag != "A":
            continue
        repeat = original[shape, n, block, "B", api]
        gap = max(value / repeat, repeat / value) - 1
        largest = max(largest, gap)
        if gap > 0.01:
            raise ValueError(f"same executable exceeds 1% at {shape}/{n}/{api}/{block}")
        if args.trials:
            first = original[shape, n, block, "new", api]
            second = refined[shape, n, block, "new", api]
            print("Ir/op", shape, n, block, api, *(f"{x:.1f}" for x in (value, repeat, first, second)))
    print(f"Same-binary N-to-2N control maximum, both directions: {largest:.3%}")


if __name__ == "__main__":
    main()
