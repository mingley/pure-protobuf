"""Recheck every higher batch p99 median common to the two comparison runs."""
from collections import defaultdict
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import sys

ROLES = ("pbrs", "trial")
SINGLE, BATCH, FILENAME = 10001, 2001, "recheck.jsonl"
LONG = False


def flags(root, name):
    results = defaultdict(list)
    for line in (root / name / "times.jsonl").read_text().splitlines():
        _, case, op, values = json.loads(line)
        results[case, op].append([values[key][2] for key in ROLES])
    if len(results) != 84 or any(len(v) != 12 for v in results.values()):
        raise ValueError("expected 12 pairs in each of 84 cells")
    return {key for key, rows in results.items()
            if median(x for x, _ in rows) < median(y for _, y in rows)}


def schedule(root):
    cells = sorted(flags(root, "trial") & flags(root, "confirm"))
    if LONG:
        # Only sparse slice read and sparse-u slice clone remained slower
        # in all three batch summaries. Include both matched text variants.
        cells = [(case, op) for case in ("sparse", "sparse-u")
                 for op in ("slice-read", "slice-clone")]
    for block in range(24):
        for pos in range(len(cells)):
            i = (pos + block % 12) % len(cells)
            case, op = cells[i]
            for batch in (1, 4 if case in ("sx", "ascii", "utf8") else 12):
                order = ROLES[::-1] if (block + i + block // 12 + batch) % 2 else ROLES
                yield block, case, op, batch, order


def run(root):
    if os.sched_getaffinity(0) != {0}:
        raise ValueError("pin to CPU 0 with taskset")
    data = Path(os.environ["SX_GRPC_DIR"]) / "codec/data"
    with (root / FILENAME).open("x") as output:
        for block, case, op, batch, order in schedule(root):
            result = {}
            for role in order:
                exe = (root if role == "pbrs" else root / "trial") / "time"
                count = SINGLE if batch == 1 else BATCH
                cmd = [exe, data, case, op, str(count), str(batch), "pbrs"]
                result[role] = list(map(int, subprocess.check_output(cmd, text=True).split()))
            print(json.dumps([block, case, op, batch, result]), file=output, flush=True)


def replay(root):
    rows = (root / FILENAME).read_text().splitlines()
    groups = defaultdict(list)
    for row, expected in zip(map(json.loads, rows), schedule(root), strict=True):
        block, case, op, batch, values = row
        if (block, case, op, batch, tuple(values)) != expected:
            raise ValueError(row)
        pair = []
        for role in ROLES:
            cpu, p50, p99, size, n = values[role]
            if (size != batch or n != (SINGLE if batch == 1 else BATCH)
                    or not cpu > 0 or not 0 < p50 <= p99):
                raise ValueError(row)
            pair.append((cpu / (batch * n), p50 / batch, p99 / batch))
        groups[case, op, batch].append(pair)
    print("case mode batch  old CPU p50 p99  new CPU p50 p99  new wins CPU p50 p99")
    for key, pairs in sorted(groups.items()):
        print(*key, end="  ")
        for col in zip(*pairs):
            print(*(f"{median(xs):.2f}" for xs in zip(*col)), end="  ")
        print(*(sum(new[i] < old[i] for old, new in pairs) for i in range(3)))


if __name__ == "__main__":
    if sys.argv[1:2] == ["--long"]:
        del sys.argv[1]
        LONG = True
        SINGLE, BATCH, FILENAME = 40001, 4001, "long.jsonl"
    if len(sys.argv) == 3 and sys.argv[1] == "run":
        run(Path(sys.argv[2]))
    elif len(sys.argv) <= 2:
        replay(Path(sys.argv[1]) if len(sys.argv) == 2 else Path(__file__).parent)
    else:
        raise SystemExit("recheck.py [--long] [RESULTS] or recheck.py [--long] run RESULTS")
