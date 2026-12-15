"""Collect or replay the generated SX Large ownership comparison."""
import argparse
import json
import os
import re
import subprocess
from concurrent.futures import ThreadPoolExecutor
from itertools import product
from pathlib import Path
from statistics import median

PREFIXES = ("zero", "one", "eight", "64", "256", "sx")
SHAPES = PREFIXES + ("no-name", "no-note", "no-counts", "no-leaf", "no-blob",
                     "scalars", "empty", "4095", "4096", "4097", "64k")
SOURCES = ("slice", "shared")
PEERS = ("pbrs", "prost")
CELLS = [(case, f"{src}-{op}") for case, src in product(SHAPES, SOURCES)
         for op in ("drop", "read", "keep")
         if op == "drop" or case in PREFIXES and (op != "keep" or case != "zero")]
BLOCKS = 10


def samples(case):
    return 1001 if case in PREFIXES else 201


def order():
    for block in range(BLOCKS):
        for j in range(len(CELLS)):
            i = (j + block * 17) % len(CELLS)
            roles = PEERS if (i + block) % 2 == 0 else PEERS[::-1]
            yield block, *CELLS[i], roles


def run(root, exe, case, mode, n, role, *prefix):
    data = Path(os.environ["SX_GRPC_DIR"]) / "codec/data"
    args = [*prefix, root / exe, data, case, mode, str(n), role]
    return list(map(int, subprocess.check_output(args, text=True).split()))


def profile(root):
    with (root / "live.jsonl").open("x") as out:
        for case, src in product(SHAPES, SOURCES):
            live = {p: run(root, "count", case, src + "-live", 1, p) for p in PEERS}
            print(json.dumps([case, src, live]), file=out)

    def cell(key):
        case, mode = key
        result = {}
        for p in PEERS:
            req, size, n = run(root, "count", case, mode, 4, p)
            trace = root / f"{case}-{mode}-{p}.cg"
            run(root, "time", case, mode, 8, p, "valgrind", "--tool=callgrind",
                "--quiet", "--collect-atstart=no", "--toggle-collect=*record_window",
                "--compress-pos=no", "--compress-strings=no", "--separate-callers=32",
                f"--callgrind-out-file={trace}")
            ir = int(re.search(r"^summary: (\d+)$", trace.read_text(), re.M)[1])
            result[p] = [req, size, n, ir]
        return [case, mode, result]

    with (root / "costs.jsonl").open("x") as out, ThreadPoolExecutor(2) as pool:
        for row in pool.map(cell, CELLS):
            print(json.dumps(row), file=out, flush=True)


def pair(root):
    if os.sched_getaffinity(0) != {0}:
        raise ValueError("pin to CPU 0")
    with (root / "times.jsonl").open("x") as out:
        for i, case, mode, roles in order():
            result = {p: run(root, "time", case, mode, samples(case), p) for p in roles}
            print(json.dumps([i, case, mode, result]), file=out, flush=True)


def rows(root, file, expected):
    lines = (root / file).read_text().splitlines()
    for row, key in zip(map(json.loads, lines), expected, strict=True):
        *label, data = row
        if (*label, tuple(data)) != key:
            raise ValueError(row)
        if any(type(x) is not int or x < 0 for numbers in data.values() for x in numbers):
            raise ValueError(row)
        yield row


def replay(root):
    print("case input length  pbrs:full read first  prost:full read first")
    keys = product(SHAPES, SOURCES, [PEERS])
    for case, source, live in rows(root, "live.jsonl", keys):
        size = live["pbrs"][0]
        if case == "sx" and size != 114754:
            raise ValueError("wrong SX length")
        for length, full, read, saved in live.values():
            if length != size or not length or not 0 <= saved <= full or not read:
                raise ValueError(live)
        print(case, source, size, *live["pbrs"][1:], *live["prost"][1:])

    timings = {}
    for _, case, mode, result in rows(root, "times.jsonl", order()):
        pair = []
        for p in PEERS:
            cpu, p50, p99, batch, n = result[p]
            if batch != 1 or n != samples(case) or not cpu or not 0 < p50 <= p99:
                raise ValueError(result)
            pair.append((cpu / n, p50, p99))
        timings.setdefault((case, mode), []).append(pair)

    print("case operation  pbrs:req bytes Ir cpu p50 p99  prost:req bytes Ir cpu p50 p99  pbrs wins:cpu p50 p99")
    costs = ((case, mode, PEERS) for case, mode in CELLS)
    for case, mode, data in rows(root, "costs.jsonl", costs):
        pairs = timings[case, mode]
        print(case, mode, end="  ")
        for i, p in enumerate(PEERS):
            req, size, n, ir = data[p]
            if n != 4 or req % n or size % n or not ir:
                raise ValueError(data)
            medians = [median(row[i][k] for row in pairs) for k in range(3)]
            print(req // n, size // n, f"{ir/8:.2f}", *(f"{x:.2f}" for x in medians), end="  ")
        print(*(sum(a[k] < b[k] for a, b in pairs) for k in range(3)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", nargs="?", choices=("profile", "pair", "replay"), default="replay")
    parser.add_argument("folder", nargs="?", type=Path, default=Path(__file__).parent)
    args = parser.parse_args()
    {"profile": profile, "pair": pair, "replay": replay}[args.action](args.folder)
