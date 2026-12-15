"""Profile and replay PK-33e with the generated Rust SX consumer on Linux."""
import json
import os
import re
import subprocess
import sys
from itertools import product
from pathlib import Path
from statistics import median

CASES = ("s25", "s0", "s3", "s23", "s24", "s26", "s27", "s30", "s31", "s80",
         "u25", "u27", "dense", "mixed", "sparse", "strings")
CELLS = [(case, f"{source}-{operation}") for case, source, operation in
         product(CASES, ("slice", "shared"), ("drop", "read", "clone", "write"))]
BUILDS = ("base", "trial")
N = 401


def batch(case):
    return {"dense": 8, "mixed": 16, "sparse": 8, "strings": 2}.get(case, 128)


def run(folder, exe, case, mode, n, *prefix):
    data = Path(os.environ["SX_GRPC_DIR"]) / "codec/data"
    cmd = [*prefix, folder / exe, data, case, mode, str(n), str(batch(case))]
    return list(map(int, subprocess.check_output(cmd, text=True).split()))


def profile(folder):
    with (folder / "costs.jsonl").open("x") as f:
        for case, mode in CELLS:
            counts = run(folder, "count", case, mode, 4)
            trace = folder / f"{case}-{mode}.cg"
            run(folder, "time", case, mode, 8,
                "valgrind", "--tool=callgrind", "--quiet", "--collect-atstart=no",
                "--toggle-collect=*record_window", "--compress-pos=no",
                "--compress-strings=no", "--separate-callers=32",
                f"--callgrind-out-file={trace}")
            ir = int(re.search(r"^summary: (\d+)$", trace.read_text(), re.M)[1])
            print(json.dumps([case, mode, counts, ir]), file=f, flush=True)


def schedule():
    # Replay the same six blocks with each process pair reversed.
    for block in range(12):
        reverse, offset = divmod(block, 6)
        for i in range(len(CELLS)):
            index = (i + 47 * offset) % len(CELLS)
            order = BUILDS[::-1] if (index + offset + reverse) % 2 else BUILDS
            yield block, *CELLS[index], order


def pair(root):
    if os.sched_getaffinity(0) != {0}:
        raise ValueError("use taskset -c 0 like run-codec.sh")
    with (root / "times.jsonl").open("x") as f:
        for block, case, mode, order in schedule():
            times = {k: run(root / k, "time", case, mode, N) for k in order}
            print(json.dumps([block, case, mode, times]), file=f)


def costs(path):
    result = {}
    for key, row in zip(CELLS, map(json.loads, path.read_text().splitlines()), strict=True):
        case, mode, counts, ir = row
        calls, size, n = counts
        if (key != (case, mode) or any(type(x) is not int or x < 0 for x in [*counts, ir])
                or n != 4 * batch(case) or calls % n or size % n or not ir):
            raise ValueError(f"bad profile {row}")
        result[key] = (calls // n, size // n, ir / (2 * n))
    return result


def replay(root):
    profiles = {k: costs(root / k / "costs.jsonl") for k in BUILDS}
    samples = {}
    rows = map(json.loads, (root / "times.jsonl").read_text().splitlines())
    for expected, row in zip(schedule(), rows, strict=True):
        block, case, mode, result = row
        if (block, case, mode, tuple(result)) != expected:
            raise ValueError(f"unexpected timing {row}")
        for build, timing in result.items():
            cpu, p50, p99, size, repeats = timing
            if (any(type(x) is not int or x <= 0 for x in timing)
                    or size != batch(case) or repeats != N or p50 > p99):
                raise ValueError(f"invalid timing {row}")
            samples.setdefault((case, mode, build), []).append(
                (cpu / (N * size), p50 / size, p99 / size))
    print("case mode  base:req B Ir CPU p50 p99  trial:req B Ir CPU p50 p99  Ir% wins:cpu p50 p99")
    regressions = []
    for cell in CELLS:
        a, b = [profiles[k][cell] for k in BUILDS]
        times = [samples[cell + (k,)] for k in BUILDS]
        diff = (b[2] / a[2] - 1) * 100
        if any(y > 1.01 * x for x, y in zip(a, b)):
            regressions.append(cell)
        print(*cell, end="  ")
        for (calls, size, ir), t in zip((a, b), times):
            print(calls, size, f"{ir:.2f}", *(f"{median(x):.2f}" for x in zip(*t)), end="  ")
        wins = [sum(y[i] < x[i] for x, y in zip(*times)) for i in range(3)]
        print(f"{diff:+.2f}", *wins)
    print("Over 1% in instructions, requests or requested bytes", regressions)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "profile":
        profile(Path(sys.argv[2]))
    elif len(sys.argv) == 3 and sys.argv[1] == "pair":
        pair(Path(sys.argv[2]))
    elif len(sys.argv) <= 2:
        replay(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).resolve().parent)
    else:
        raise SystemExit("compare.py [ROOT] or compare.py profile FOLDER or compare.py pair ROOT")
