"""Counterbalanced process CPU per checked edit of a generated fixed64 array."""
import gzip
from itertools import permutations
import json
import os
from pathlib import Path
import random
from runpy import run_path
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent
P = run_path(str(HERE / "profile.py"))
ARMS, CELLS, N = P["ARMS"], P["CELLS"], P["N"]


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def jobs():
    rng = random.Random(1640)
    # All six permutations four times for each access pattern.
    orders = list(permutations(ARMS))
    for _ in range(4):
        rng.shuffle(orders)
        for order in orders:
            for shape, view in rng.sample(CELLS, len(CELLS)):
                for arm in order:
                    yield [shape, view, arm]


def throttles():
    return int(dict(line.split() for line in Path("/sys/fs/cgroup/cpu.stat").read_text().splitlines())["nr_throttled"])


def capture(root):
    cpus = sorted(os.sched_getaffinity(0))
    require(len(cpus) == 1, "pin one CPU")
    data = dict(cpu=cpus, edits=N, before=throttles(), hashes=P["hashes"](root), rows=[])
    for shape, view, arm in jobs():
        command = P["command"](root, arm, shape, view, N)
        data["rows"].append([shape, view, arm, int(subprocess.check_output(command))])
    data["after"] = throttles()
    require(data["hashes"] == P["hashes"](root), "binaries changed")
    with (root / "timing.json.gz").open("xb") as f:
        f.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))


def measured(root=HERE):
    profile = json.loads((root / "profile.json").read_text())
    data = json.loads(gzip.decompress((root / "timing.json.gz").read_bytes()))
    binaries = {f"{arm}-{shape}" for arm in ARMS for shape in P["SHAPES"]}
    require(data["hashes"] == profile["hashes"] and set(data["hashes"]) == binaries
            and len(set(data["hashes"].values())) == len(binaries)
            and all(len(bytes.fromhex(h)) == 32 for h in data["hashes"].values())
            and len(data["cpu"]) == 1 and data["before"] == data["after"] and data["edits"] == N,
            "pin, CPU or throttle mismatch")
    rows = profile["rows"]
    for case, a, b in zip(CELLS, rows[::2], rows[1::2], strict=True):
        require(a[:3] == [*case, "base"] and b[:3] == [*case, "new"]
                and 0 < b[3] <= a[3] * (1.01 if case == ("fixed", "fresh") else .98), "instruction control")
    def adjacent(arm):
        return json.loads((root / arm / "counts.json").read_text())["rows"]
    control = run_path(str(HERE.parent / "counts.py"))
    for (n, op), a, b in zip(control["EDITS"] + control["CONTROLS"],
                             adjacent("base"), adjacent("new"), strict=True):
        require(a[:3] == b[:3] == [n, op, control["operations"](n, op)]
                and 0 < b[3] <= a[3] * 1.01 and a[4] == b[4], "adjacent regression")
    result = {cell: [] for cell in CELLS}
    values = {}
    for row, expected in zip(data["rows"], jobs(), strict=True):
        shape, view, arm, ns = row
        require(row[:3] == expected and type(ns) is int and ns > 0, "schedule or time")
        values[arm] = ns
        if len(values) == 3:
            result[shape, view].append(values)
            values = {}
    return result


def report(root):
    for case, rows in measured(root).items():
        def ratio(peer):
            ratios = [row[peer] / row["new"] for row in rows]
            return f"{median(ratios):.3f}x {sum(r > 1 for r in ratios)}/{len(rows)}"
        print(*case, *(f"{a} {median(row[a] for row in rows)/N:.3f}" for a in ARMS),
              "before/new", ratio("base"), "C/new", ratio("c"))


if __name__ == "__main__":
    root = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else HERE
    if "--capture" in sys.argv:
        capture(root)
    report(root)
    if root == HERE:
        print("Same-host rebuild")
        report(root / "rebuild")
