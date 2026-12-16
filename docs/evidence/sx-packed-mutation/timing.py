"""Collect and validate paired timings on generated SX Large clones."""
from itertools import permutations
from pathlib import Path
from statistics import median
import json
import os
import random
import subprocess
import sys

ops = [f"{src}-{op}" for src in ("slice", "shared")
       for op in ("warm", "warm-edit", "stage-clone", "stage-append", "stage-write", "stage-drop")]
arms = ("base", "again", "trial", "prost")
orders = list(permutations(arms))
random.Random(14024).shuffle(orders)
n = 37


def throttle():
    info = dict(row.split() for row in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())
    return [int(info[k]) for k in ("nr_throttled", "throttled_usec")]


def collect(root):
    cpus = list(os.sched_getaffinity(0))
    if len(cpus) != 1:
        raise ValueError("expected a pinned CPU")
    data = Path(os.environ["SX_GRPC_DIR"]) / "codec/data"
    with (root / "pairs.jsonl").open("x") as dest:
        print(json.dumps([cpus, throttle()]), file=dest)
        for i, order in enumerate(orders):
            for op in ops:
                results = {}
                for arm in order:
                    path = "trial" if arm == "trial" else "base"
                    if "-stage-" in op:
                        path = "stage-" + path
                    cmd = [root / path / "time", data, "large", op, str(n),
                           "prost" if arm == "prost" else "pbrs"]
                    results[arm] = list(map(int, subprocess.check_output(cmd, text=True).split()))
                print(json.dumps([i, op, results]), file=dest, flush=True)
        print(json.dumps([list(os.sched_getaffinity(0)), throttle()]), file=dest)


def read(root):
    rows = (root / "pairs.jsonl").read_text().splitlines()
    before, after = map(json.loads, (rows[0], rows[-1]))
    cpus, stats = before
    if before != after or len(cpus) != 1 or len(stats) != 2 or any(
            type(v) is not int or v < 0 for v in cpus + stats):
        raise ValueError("cgroup throttled or affinity changed")
    result = {op: [] for op in ops}
    expected = ((i, op) for i in range(len(orders)) for op in ops)
    for key, raw in zip(expected, rows[1:-1], strict=True):
        i, op, clocks = json.loads(raw)
        if (i, op) != key or tuple(clocks) != orders[i]:
            raise ValueError(raw)
        for values in clocks.values():
            cpu, wall, tail, batch, count = values
            if any(type(v) is not int or v <= 0 for v in values) or count != n or batch != 1 or wall > tail:
                raise ValueError(raw)
        result[op].append(clocks)
    return result


def summary(root):
    for op, data in read(root).items():
        def ratio(clock, ref):
            return median(r[ref][clock] / r["trial"][clock] for r in data)

        def change(clock):
            return median(2*r["trial"][clock]/(r["base"][clock]+r["again"][clock]) - 1 for r in data)

        def spread(clock):
            return median(abs(r["base"][clock] / r["again"][clock] - 1) for r in data)

        def wins(clock):
            return sum(2*r["trial"][clock] < r["base"][clock] + r["again"][clock] for r in data)

        means = [median(r[arm][0] for r in data)/n for arm in arms]
        print(op, *(round(v, 1) for v in means), "paired CPU and elapsed p50 % change, A/A %, wins:",
              *(f"{100*change(k):+.2f} {100*spread(k):.2f} {wins(k)}" for k in (0, 1)),
              f"Prost/trial CPU {ratio(0, 'prost'):.3f}")


if __name__ == "__main__":
    folder = Path(sys.argv[1])
    if sys.argv[2:] == ["measure"]:
        collect(folder)
    summary(folder)
