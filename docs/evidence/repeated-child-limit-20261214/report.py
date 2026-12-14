"""Read archived results, or point at a directory with fresh raw JSON."""
from argparse import ArgumentParser
from collections import Counter
import gzip
import json
from math import ceil
from pathlib import Path
from statistics import median

from screen import BUILDS, CASES, PROFILE
from time_cases import CASES as TIMED, iterations

HERE = Path(__file__).resolve().parent


def read(folder, name):
    path = folder / name
    if path.is_file():
        return json.loads(path.read_text())
    return json.loads(gzip.decompress(path.with_suffix(".json.gz").read_bytes()))


def check(screen, times):
    digests = screen["sha256"]
    expected_files = {f"{name}/field.{ext}" for name in BUILDS[:-1] for ext in ("time", "alloc")}
    if set(digests) != expected_files or digests != times["sha256"]:
        raise ValueError("allocation and timing screens used different builds")
    rows = screen["rows"]
    cases = [(r["mode"], r["children"], r["operation"]) for r in rows]
    if Counter(cases) != Counter(CASES):
        raise ValueError("missing, repeated or unexpected allocation cases")
    for row, case in zip(rows, cases):
        for name in BUILDS:
            m = row[name]
            if any(type(m[k]) is not int or m[k] < 0 for k in ("calls", "bytes")):
                raise ValueError(f"invalid allocation results for {case}")
            if case in PROFILE and not m["instructions"] > 0:
                raise ValueError(f"invalid instruction count for {case}")
    cpus = times["cpus"]
    if len(cpus) != 2 or cpus[0] == cpus[1]:
        raise ValueError("expected two CPU assignments")
    expected = Counter((cpu, *case, i, name) for cpu in cpus for case in TIMED
                       for i in range(8) for name in BUILDS)
    if Counter(tuple(r[:6]) for r in times["rows"]) != expected:
        raise ValueError("unpaired timing blocks")
    if any(len(r) != 8 or min(r[6:]) <= 0 for r in times["rows"]):
        raise ValueError("expected positive CPU and elapsed nanoseconds")
    tails = Counter((cpu, op, k) for cpu in cpus for op in ("read", "write") for k in BUILDS)
    if Counter(tuple(r[:3]) for r in times["tails"]) != tails or any(
        len(values) != 4096 or min(values) < 0 for *_, values in times["tails"]
    ):
        raise ValueError("incomplete tails")


def pair(values):
    cpu, elapsed = values
    return f"{cpu:.3f}/{elapsed:.3f}"


def show(screen, times, case_filter):
    check(screen, times)
    print("Allocation cases:", len(CASES), "  cgroup throttle events:", times["throttles"])
    for name in ("cap", "fifth"):
        print(name, "vs current, number of increases and decreases")
        for k in ("calls", "bytes"):
            delta = [r[name][k] - r["current"][k] for r in screen["rows"]]
            print(k, sum(v > 0 for v in delta), sum(v < 0 for v in delta))
    print("case operation  calls/bytes/instructions", *BUILDS)
    selected = 0
    for row in screen["rows"]:
        case = row["mode"] + str(row["children"])
        if case_filter and case != case_filter:
            continue
        selected += 1
        values = [row[k] for k in BUILDS]
        print(case, row["operation"], *(f"{v['calls']}/{v['bytes']}/{v.get('instructions', '-')}"
                                       for v in values))
    if not selected:
        raise ValueError(f"unknown case: {case_filter}")
    data = {tuple(r[:6]): r[6:] for r in times["rows"]}
    print("CPU/elapsed ns for current, then paired peer time / current time", *BUILDS[1:])
    for case in TIMED:
        if case_filter and case_filter != case[0] + str(case[1]):
            continue
        for cpu in times["cpus"]:
            baseline = [data[cpu, *case, i, "current"] for i in range(8)]
            count = iterations(case)
            values = [pair(median(axis) / count for axis in zip(*baseline))]
            for name in BUILDS[1:]:
                ratios = []
                for i, (base_cpu, base_elapsed) in enumerate(baseline):
                    peer_cpu, peer_elapsed = data[cpu, *case, i, name]
                    ratios.append((peer_cpu / base_cpu, peer_elapsed / base_elapsed))
                values.append(pair(map(median, zip(*ratios))))
            print(*case, cpu, *values)
    if not case_filter or case_filter == "sharehighafter5":
        print("sharehighafter5 single-operation p50/p99 ns including clock")
        for cpu, op, label, values in times["tails"]:
            ordered = sorted(values)
            print(cpu, op, label, *(ordered[ceil(q * len(values)) - 1] for q in (0.5, 0.99)))


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--case")
    parser.add_argument("--results", type=Path, default=HERE)
    parser.add_argument("--repeat", action="store_true", help="read repeat.json instead of times.json")
    args = parser.parse_args()
    show(read(args.results, "screen.json"), read(args.results, "repeat.json" if args.repeat else "times.json"), args.case)
