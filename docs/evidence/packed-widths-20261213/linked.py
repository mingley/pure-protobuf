"""Compare both decoder branches inside the same executable for each layout."""
import hashlib
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess
import sys

CASES = [
    ("groups", "readgroup", 1, 8000), ("groups", "readgroup", 64, 8000),
    ("groups", "readalternating", 256, 6000), ("controls", "readpairs", 256, 18000),
    ("controls", "readnegative", 256, 4000), ("controls", "readmixed", 256, 10000),
    ("controls", "readlarge", 256, 7000), ("controls", "readnine", 256, 7000),
    ("controls", "readlarge", 2, 120000), ("controls", "readrange", 256, 9000),
    ("controls", "cachedlarge", 256, 400000), ("controls", "parse", 256, 140000),
    ("segments", "appendsplit", 16, 50000), ("segments", "parseeight", 256, 10000),
    ("segments", "readeight", 256, 10000),
]


def capture():
    cpu = max(os.sched_getaffinity(0))
    os.sched_setaffinity(0, {cpu})
    executables = [Path(x) / "joint.time" for x in ("controls", "segments", "groups")]
    hashes = {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in executables}
    rows = {op + str(n): [] for _, op, n, _ in CASES}
    for block in range(32):
        order = CASES.copy()
        random.Random(4100 + block // 2).shuffle(order)
        for i, (layout, op, n, count) in enumerate(order):
            sample = {}
            for branch in ("base", "trial")[::1 if (block + i) % 2 else -1]:
                line = subprocess.check_output(
                    [Path(layout) / "joint.time", "pbrs", op, str(n), str(count)],
                    text=True, env=dict(os.environ, PK04R=branch))
                sample[branch] = [int(t) for t in line.split(",")[:2]]
            rows[op + str(n)].append(sample)
    return dict(cpu=cpu, sha256=hashes, samples=rows)


def report(data):
    if data["samples"].keys() != {op + str(n) for _, op, n, _ in CASES}:
        raise ValueError("unexpected set of cases")
    print("case           base/trial (CPU, elapsed)  faster CPU pairs")
    for _, op, n, _ in CASES:
        name = op + str(n)
        pairs = data["samples"][name]
        if len(pairs) != 32 or any(
            pair.keys() != {"base", "trial"} or any(
                len(times) != 2 or not all(type(n) is int and n > 0 for n in times)
                for times in pair.values()
            ) for pair in pairs
        ):
            raise ValueError(name)
        cpu, wall = ([r["base"][j] / r["trial"][j] for r in pairs] for j in [0, 1])
        print(f"{name:15} {median(cpu):.4f} {median(wall):.4f}             "
              f"{sum(v > 1 for v in cpu)}/32")


if __name__ == "__main__":
    if sys.argv[1:] == ["--capture"]:
        result = capture()
        with Path("linked.json").open("x") as f:
            json.dump(result, f)
            f.write("\n")
    else:
        result = json.loads(Path(sys.argv[1]).read_text())
    report(result)
