"""Identical uninstrumented server binary, two fresh starts per case per block."""
import gzip
import hashlib
import json
import os
from pathlib import Path
from runpy import run_path
from statistics import median
from types import SimpleNamespace
import sys

# Keep the original 10,000 RPCs per launch even when imported with the shorter trace.
c = SimpleNamespace(**run_path("docs/evidence/rx-10j/compare.py"))


def jobs():
    return (job for job in c.jobs(False) if job[2].startswith("aa-"))


def capture(path, binary):
    c.require(not path.exists() and not os.environ.get("LD_PRELOAD"), "path or observer")
    def digest():
        return hashlib.sha256(binary.read_bytes()).hexdigest()
    data = dict(sha256=digest(), commands=c.setup(False), workers=2, cpus=sorted(os.sched_getaffinity(0)),
                start=c.cpu(), rows=[])
    for job in jobs():
        row = c.run(binary, binary, job)
        c.check(row, job)
        data["rows"].append(row)
    data["end"] = c.cpu()
    c.require(data["sha256"] == digest(), "changed binary")
    with gzip.open(path, "xt") as stream:
        json.dump(data, stream, separators=(",", ":"))


def report(path):
    with gzip.open(path, "rt") as f:
        data = json.load(f)
    c.require(data["commands"] == c.setup(False) and data["workers"] == 2, "configuration")
    print(data["sha256"], data["cpus"], data["end"]["nr_throttled"] - data["start"]["nr_throttled"], "throttles")
    rows = {}
    for row, job in zip(data["rows"], jobs(), strict=True):
        c.check(row, job)
        rows[tuple(job)] = row["metrics"]
    for case in c.CASES:
        for key in [c.FIRST, c.TOTAL, "throughput_qps"]:
            if case == "unary" and key == c.FIRST:
                continue
            def value(b, arm):
                v = rows[b, case, arm][key]
                return v if key == "throughput_qps" else v["p99_nanos"] / 1000
            pairs = [[value(i, arm) for arm in c.ARMS[:2]] for i in range(len(c.orders))]
            ratios = [y / x if key == "throughput_qps" else x / y for x, y in pairs]
            print(case, key, round(median(x for pair in pairs for x in pair), 2),
                  *[round(v, 3) for v in (min(ratios), median(ratios), max(ratios))])


if __name__ == "__main__":
    out = Path(sys.argv[1])
    if len(sys.argv) > 2:
        capture(out, Path(sys.argv[2]).resolve())
    report(out)
