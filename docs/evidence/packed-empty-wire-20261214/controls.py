"""Recheck wall and CPU time in the original executable and a smaller one."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import random
from statistics import median
from compare_runs import HERE, shared

measure = shared.measure
measure.PEERS = ("pbrs",)
measure.MODES = {"cpu": 24}
selected = ("empty1", "fullsend1", "fullforward16", "fulledit16", "fullread16", "clone1",
            "cycle1", "fullsharecycle16", "read1", "read16", "parse256", "split256")
measure.CASES = {case: shared.CASES[case] * 6 for case in selected}
builds = ("base", "trial")
panels = ("samples", "single")


def capture(path, cpus):
    hashes = {p: {b: hashlib.sha256(Path(p, b + ".time").read_bytes()).hexdigest()
                  for b in builds} for p in panels}
    rows = []
    before = measure.cgroup()
    for cpu in cpus:
        os.sched_setaffinity(0, {cpu})
        for block in range(measure.MODES["cpu"]):
            order = list(selected)
            random.Random(4168 + block // 2).shuffle(order)
            for i, case in enumerate(order):
                direction = 1 if (i + block) % 2 else -1
                for panel in panels[::direction]:
                    for build in builds[::direction if panel == "samples" else -direction]:
                        data = measure.sample(f"{panel}/{build}", "pbrs", case, "cpu", block)
                        rows.append((cpu, panel, block, case, build, *data[:3]))
    delta = {k: n - before[k] for k, n in measure.cgroup().items()}
    with gzip.open(path, "xt") as f:
        json.dump(dict(sha256=hashes, cgroup_delta=delta, rows=rows), f, separators=(",", ":"))


def report(path, refs):
    with gzip.open(path, "rt") as f:
        data = json.load(f)
    print("Throttle events", data["cgroup_delta"]["nr_throttled"])
    pairs = dict()
    for cpu, panel, block, case, build, n, t, w in data["rows"]:
        key = cpu, panel, block, case, build
        if key in pairs or measure.CASES[case] != n or min(int(t), int(w)) <= 0:
            raise ValueError(f"invalid measurement {key}")
        pairs[key] = int(t) / n, int(w) / n
    for ref in refs:
        cpu = ref["cpu"]
        if any(data["sha256"]["samples"][b] != ref["sha256"][b + ".time"] for b in builds):
            raise ValueError("different joint binaries")
        print("CPU", cpu, "median old/new in 24 pairs, CPU then elapsed time")
        print("case              joint           single")
        for case in selected:
            ratios = []
            for p in panels:
                paired = [[pairs.pop((cpu, p, i, case, b)) for b in builds]
                          for i in range(measure.MODES["cpu"])]
                ratios.extend(median(a[k] / b[k] for a, b in paired) for k in (0, 1))
            print(f"{case:15}", *(f"{v:.4f}" for v in ratios))
    if pairs:
        raise ValueError("unexpected additional samples")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", action="store_true")
    parser.add_argument("--results", type=Path, default=HERE)
    args = parser.parse_args()
    root = Path("samples") if args.capture else args.results
    refs = [json.loads((root / (name + ".json")).read_text()) for name in ("paired", "long")]
    path = root / "controls.json.gz"
    if args.capture:
        capture(path, [ref["cpu"] for ref in refs])
    report(path, refs)
