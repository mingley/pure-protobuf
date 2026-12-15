"""PK-33f. Collect one run in an empty results directory or validate and print it."""
from itertools import product
import json
import os
from pathlib import Path
import re
from statistics import median
import subprocess
import sys

DRIVERS = ("pbrs", "prost")
ORIGINAL = ("sx", "ascii", "utf8")
FRAMES = ORIGINAL + ("dense", "sparse", "dense-u", "sparse-u")
SOURCES = ("slice", "shared")
OPS = ("drop", "read", "clone", "write", "edit", "keep")
PARTS = ("validate", "slots", "copies", "run")
CELLS = [(case, f"{source}-{op}") for case, source, op in product(FRAMES, SOURCES, OPS)]
CELLS.extend((case, f"parts-{op}") for case, op in product(ORIGINAL, PARTS))
N = 401
SINGLE = False


def batch(case):
    if SINGLE:
        return 1
    return 4 if case in ORIGINAL else 12


def order():
    for block in range(12):
        for pos in range(len(CELLS)):
            index = (pos + 41 * (block % 6)) % len(CELLS)
            sequence = DRIVERS[::-1] if (index + block + block // 6) % 2 else DRIVERS
            yield block, *CELLS[index], sequence


def invoke(root, binary, case, mode, peer, n, *prefix):
    data = Path(os.environ["SX_GRPC_DIR"]) / "codec/data"
    if "trial" in DRIVERS:
        if peer == "pbrs":
            root = root.parent
        peer = "pbrs"
    command = [*prefix, root / binary, data, case, mode, str(n), str(batch(case)), peer]
    return list(map(int, subprocess.check_output(command, text=True).split()))


def profile(root):
    with (root / "live.jsonl").open("x") as out:
        for case, source in product(FRAMES, SOURCES):
            values = {peer: invoke(root, "count", case, source + "-live", peer, 1)
                      for peer in DRIVERS}
            print(json.dumps([case, source, values]), file=out, flush=True)
    with (root / "costs.jsonl").open("x") as out:
        for case, mode in CELLS:
            values = {}
            for peer in DRIVERS:
                calls, size, count = invoke(root, "count", case, mode, peer, 4)
                trace = root / f"{case}-{mode}-{peer}.cg"
                invoke(root, "time", case, mode, peer, 8,
                       "valgrind", "--tool=callgrind", "--quiet", "--collect-atstart=no",
                       "--toggle-collect=*record_window", "--compress-pos=no",
                       "--compress-strings=no", "--separate-callers=32",
                       f"--callgrind-out-file={trace}")
                ir = int(re.search(r"^summary: (\d+)$", trace.read_text(), re.M)[1])
                values[peer] = [calls, size, count, ir]
            print(json.dumps([case, mode, values]), file=out, flush=True)


def times_file():
    return "single" if SINGLE else "times"


def pair(root):
    if os.sched_getaffinity(0) != {0}:
        raise ValueError("pin to CPU 0 with taskset")
    with (root / f"{times_file()}.jsonl").open("x") as out:
        for block, case, mode, peers in order():
            values = {k: invoke(root, "time", case, mode, k, N) for k in peers}
            print(json.dumps([block, case, mode, values]), file=out)


def rows(root, name, keys):
    lines = (root / f"{name}.jsonl").read_text().splitlines()
    for expected, row in zip(keys, map(json.loads, lines), strict=True):
        *key, values = row
        if tuple(key) != expected[:-1] or tuple(values) != expected[-1]:
            raise ValueError(f"wrong order in {name}: {row}")
        if any(type(i) is not int or i < 0 for fields in values.values() for i in fields):
            raise ValueError(f"bad value in {name}: {row}")
        yield (*key, values)


def replay(root):
    first, other = DRIVERS
    if SINGLE:
        return report_timings(root, first, other)
    print(f"retained bytes: full, siblings emptied, detached first ({first} then {other})")
    for case, source, values in rows(root, "live", product(FRAMES, SOURCES, [DRIVERS])):
        for full, cleared, saved in values.values():
            if not full >= cleared >= saved or not cleared:
                raise ValueError(values)
        if first == "trial" and values[first] != values[other]:
            raise ValueError(f"changed retention: {case}, {source}")
        print(case, source, *values.values())
    report_timings(root, first, other)


def report_timings(root, first, other):
    samples = {}
    for _, case, mode, values in rows(root, times_file(), order()):
        for peer in DRIVERS:
            cpu, p50, p99, size, n = values[peer]
            if n != N or size != batch(case) or not cpu or not 0 < p50 <= p99:
                raise ValueError(values)
            samples.setdefault((case, mode, peer), []).append(
                (cpu / (n * size), p50 / size, p99 / size))
    fields = "CPU p50 p99" if SINGLE else "req B Ir CPU p50 p99"
    print(f"case mode  {first}:{fields}  {other}:{fields}  {first} wins CPU p50 p99")
    costs = {}
    records = ((c, m, None) for c, m in CELLS) if SINGLE else rows(
        root, "costs", ((c, m, DRIVERS) for c, m in CELLS))
    for case, mode, values in records:
        print(case, mode, end="  ")
        for peer in DRIVERS:
            if values is not None:
                calls, size, n, ir = values[peer]
                if n != 4 * batch(case) or calls % n or size % n or not ir:
                    raise ValueError(values)
                costs[case, mode, peer] = calls // n, size // n
                print(*costs[case, mode, peer], f"{ir / (n * 2):.2f}", end=" ")
            times = samples[case, mode, peer]
            print(*(f"{median(t):.2f}" for t in zip(*times)), end="  ")
        pairs = [samples[case, mode, peer] for peer in DRIVERS]
        print(*(sum(a[i] < b[i] for a, b in zip(*pairs, strict=True)) for i in range(3)))
    if SINGLE:
        return
    if first == "trial":
        for case, mode in CELLS:
            if costs[case, mode, first] != costs[case, mode, other]:
                raise ValueError(f"changed allocations: {case}, {mode}")
        return
    for case, peer in product(ORIGINAL, DRIVERS):
        for source in SOURCES:
            observed = costs[case, source + "-drop", peer]
            isolated = tuple(map(sum, zip(*(costs[case, "parts-" + op, peer] for op in PARTS))))
            if observed != isolated:
                raise ValueError((case, source, peer, observed, isolated))


if __name__ == "__main__":
    default = Path(__file__).parent
    if sys.argv[1:2] == ["--trial"]:
        del sys.argv[1]
        DRIVERS = ("trial", "pbrs")
        CELLS = [(c, m) for c, m in CELLS if not m.startswith("parts-")]
        default = default / "trial"
    if sys.argv[1:2] == ["--single"]:
        del sys.argv[1]
        SINGLE = True
        N = 10001
        CELLS = [(c, m) for c, m in CELLS if m.endswith("-drop")]
        if sys.argv[1:2] == ["profile"]:
            raise SystemExit("use pair for single-operation latency")
    if len(sys.argv) == 3 and sys.argv[1] in {"profile", "pair"}:
        (profile if sys.argv[1] == "profile" else pair)(Path(sys.argv[2]))
    elif len(sys.argv) <= 2:
        replay(Path(sys.argv[1]) if len(sys.argv) == 2 else default)
    else:
        raise SystemExit("measure.py [--trial] [--single] [ROOT] or measure.py [--trial] [--single] profile|pair ROOT")
