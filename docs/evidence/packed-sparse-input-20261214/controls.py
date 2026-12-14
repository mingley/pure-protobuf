"""Recheck flagged controls in longer alternating pairs of the same binaries."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import random
from statistics import median
from compare_runs import HERE, CASES, measure

SELECTED = ("batchparse65536", "batchemptyparse65536", "batchread65536", "batchcycle65536",
            "batchread128", "fullforward16", "fulledit16", "fullsend1", "read1", "read4",
            "read16", "shareread1", "mixed16")
BUILDS = ("base", "trial")
measure.MODES = {"cpu": 24}
measure.CASES = {case: CASES[case] * 6 for case in SELECTED}


def capture(path, cpus):
    hashes = {b: hashlib.sha256(Path(b + ".time").read_bytes()).hexdigest() for b in BUILDS}
    rows = []
    before = measure.cgroup()
    for cpu in cpus:
        os.sched_setaffinity(0, {cpu})
        for block in range(measure.MODES["cpu"]):
            order = list(SELECTED)
            random.Random(4168 + block // 2).shuffle(order)
            for i, case in enumerate(order):
                for build in BUILDS[::1 if (i + block) % 2 else -1]:
                    values = measure.sample(build, "pbrs", case, "cpu", block)
                    rows.append((cpu, block, case, build, *values[:3]))
    delta = {k: n - before[k] for k, n in measure.cgroup().items()}
    with gzip.open(path, "xt") as f:
        json.dump(dict(sha256=hashes, cgroup_delta=delta, rows=rows), f, separators=(",", ":"))


def report(path, refs):
    with gzip.open(path, "rt") as f:
        data = json.load(f)
    print("Throttle events", data["cgroup_delta"]["nr_throttled"])
    pairs = {}
    for cpu, block, case, build, n, t, w in data["rows"]:
        key = cpu, block, case, build
        if key in pairs or measure.CASES[case] != n or min(int(t), int(w)) <= 0:
            raise ValueError(f"invalid measurement {key}")
        pairs[key] = int(t) / n, int(w) / n
    for ref in refs:
        cpu = ref["cpu"]
        if any(data["sha256"][b] != ref["sha256"][b + ".time"] for b in BUILDS):
            raise ValueError("different timing binaries")
        print("CPU", cpu, "median old/new in 24 pairs, CPU then elapsed time")
        for case in SELECTED:
            paired = [[pairs.pop((cpu, i, case, b)) for b in BUILDS]
                      for i in range(measure.MODES["cpu"])]
            ratios = [median(a[k] / b[k] for a, b in paired) for k in (0, 1)]
            print(f"{case:23}", *(f"{v:.4f}" for v in ratios))
    if pairs:
        raise ValueError("unexpected additional samples")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", action="store_true")
    args = parser.parse_args()
    if not args.capture:
        os.chdir(HERE)
    refs = [json.loads(Path(name + ".json").read_text()) for name in ("paired", "long")]
    path = Path("controls.json.gz")
    if args.capture:
        capture(path, [ref["cpu"] for ref in refs])
    report(path, refs)
