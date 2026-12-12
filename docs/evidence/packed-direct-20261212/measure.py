"""Collect or recheck a PK-14c run with the original PK-14b generated peers."""
import argparse
import csv
import gzip
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "packed-fixed-20261212"))
from compare import CASES, HEAP, order

HEADER = "allocator n input pass output round binary writes cpu_ns wall_ns allocs bytes".split()
PEERS = ("base", "trial", "prost")


def schedule():
    for heap in (False, True):
        for setting, n, source, phase, out, i, peer, writes in order(heap):
            # Keep the original workload order. Use one unmodified Prost control.
            if peer == "pbrs":
                for version in ("base", "trial") if i % 4 in (1, 2) else ("trial", "base"):
                    yield setting, n, source, phase, out, i, version, writes
            else:
                yield setting, n, source, phase, out, i, peer, writes


def collect(path):
    if any(k.startswith("MALLOC_") or k in ("GLIBC_TUNABLES", "LD_PRELOAD") for k in os.environ):
        raise SystemExit("remove allocator overrides")
    if not os.confstr("CS_GNU_LIBC_VERSION").startswith("glibc "):
        raise SystemExit("heap control requires glibc")
    with gzip.open(path, "xt", newline="") as output:
        writer = csv.writer(output, lineterminator="\n")
        writer.writerow(HEADER)
        for key in schedule():
            setting, n, source, phase, out, i, version, writes = key
            env = os.environ.copy()
            if setting == "heap":
                env["GLIBC_TUNABLES"] = HEAP
            binary = "trial" if version == "trial" else "base"
            peer = "prost" if version == "prost" else "pbrs"
            cmd = [f"./{binary}.{'cpu' if i else 'alloc'}", peer, source, phase, out, str(n), str(writes)]
            cpu, wall, calls, size = map(int, subprocess.check_output(cmd, env=env).split(b","))
            if i and (calls or size):
                raise ValueError("counters enabled while timing")
            writer.writerow([*key, cpu if i else "", wall if i else "",
                             "" if i else calls, "" if i else size])


def read(path):
    data = {}
    with gzip.open(path, "rt", newline="") as file:
        reader = csv.reader(file)
        if next(reader) != HEADER:
            raise ValueError("invalid header")
        for key, row in zip(schedule(), reader, strict=True):
            if row[:8] != list(map(str, key)) or len(row) != len(HEADER):
                raise ValueError(f"expected {key}, found {row}")
            *case, i, peer, count = key
            if i:
                cpu, wall = map(int, row[8:10])
                if min(cpu, wall) <= 0 or row[10:] != ["", ""]:
                    raise ValueError(row)
                pair = cpu / count / 1000, wall / count / 1000
            else:
                calls, size = map(int, row[10:])
                if min(calls, size) < 0 or row[8:10] != ["", ""] or calls % count or size % count:
                    raise ValueError(row)
                if case[-1] == "owned" and size < 4 * case[1] * count:
                    raise ValueError("missing owned-output allocation")
                pair = calls // count, size // count
            data[tuple(case), peer, i] = pair
    return data


def summarize(data):
    for allocator in ("default", "heap"):
        for args in CASES:
            case = (allocator, *args)
            if (case, "base", 0) not in data:
                continue
            result = dict(zip(HEADER[:5], case))
            for col, unit in enumerate(("cpu_us", "wall_us")):
                values = {p: [data[case, p, i][col] for i in range(1, 9)] for p in PEERS}
                times = {p: median(v) for p, v in values.items()}
                for p in ("base", "prost"):
                    ratios = [a / b for a, b in zip(values[p], values["trial"])]
                    times[p + "_over_trial"] = median(ratios)
                    times[p + "_ge_3x"] = sum(r >= 3 for r in ratios)
                    times[p + "_faster"] = sum(r < 1 for r in ratios)
                result[unit] = times
            for col, unit in enumerate(("allocs", "bytes")):
                result[unit] = {p: data[case, p, 0][col] for p in PEERS}
            yield result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    parser.add_argument("path", type=Path)
    args = parser.parse_args()
    if args.run:
        collect(args.path)
    print(json.dumps({"tier": "dev-loop", "pairs": 8,
                      "results": list(summarize(read(args.path)))}, indent=2))
