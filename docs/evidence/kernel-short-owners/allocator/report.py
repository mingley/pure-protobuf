"""Validate every sample against its replay inputs and print the complete comparison."""
import csv
import gzip
import sys
from collections import defaultdict
from pathlib import Path
from statistics import median
from measure import schedule, FIELDS, ARMS


def main(path):
    samples = defaultdict(lambda: defaultdict(list))
    with gzip.open(path / "alloc.csv.gz", "rt") as f:
        data = csv.reader(f)
        assert next(data) == FIELDS
        for row, (expected, _) in zip(data, schedule(path), strict=True):
            assert row[:-2] == list(map(str, expected))
            alloc, case, mode, block, _, role, _, rounds, calls = expected
            real, floor = map(int, row[-2:])
            series = samples[alloc, case, mode][role]
            assert min(real, floor) > 0 and block == len(series)
            series.append((real / rounds, floor / rounds, calls))
    print("# Allocation replay by fixture")
    print("""
Times are median process CPU ns per lifetime over eight blocks. Calls include
allocations and resizes. Each triple is base, compact, C. Repeat uses the
base stream. The loop controls use the same handles without allocator calls.
Wins count paired blocks with lower real time. See [method](README.md).

| Heap | Fixture | Edits | Calls | Base | Repeat | Compact | C | Loop controls | Compact < both bases | Compact < C |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|""")
    for key, data in sorted(samples.items()):
        assert all(len(data[a]) == 8 for a in ARMS)
        triple = ("base", "compact", "upb")
        calls = " / ".join(str(data[a][0][2]) for a in triple)
        loop = " / ".join(f"{median(v[1] for v in data[a]):,.1f}" for a in triple)
        raw = [[v[0] for v in data[a]] for a in ARMS]
        both = sum(c < min(a, b) for a, b, c, _ in zip(*raw))
        vs_c = sum(c < u for _, _, c, u in zip(*raw))
        times = [f"{median(x):,.1f}" for x in raw]
        print("|", " | ".join((*key, calls, *times, loop, f"{both}/8", f"{vs_c}/8")), "|")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
