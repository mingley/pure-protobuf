"""Measure the packed API. Each input is independent of the generated Prost comparison."""
import argparse
import gzip
import json
import os
from pathlib import Path
import random
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-construction-20261211"))
import measure

CASES = {state + str(n): iters for state in ("fresh", "reserved")
         for n, iters in ((1, 40000), (2, 30000), (3, 20000), (8, 10000))}
measure.PEERS = ("wire", "slice")
BUILDS = ("base", "trial")
BLOCKS, COUNT = 16, 1024


def capture_tails(path):
    rows = []
    for block in range(BLOCKS):
        order = list(CASES)
        random.Random(972 + block // 2).shuffle(order)
        for i, case in enumerate(order):
            for peer in measure.PEERS[::1 if (i + block) % 2 else -1]:
                for build in BUILDS[::1 if (i + block + measure.PEERS.index(peer)) % 2 else -1]:
                    out = subprocess.check_output(["./" + build + ".time", peer,
                                                   case[:-1], case[-1], str(COUNT), "tails"])
                    rows.append([block, case, peer, build, list(map(int, out.splitlines()))])
    with gzip.open(path, "xt") as output:
        json.dump(rows, output, separators=(",", ":"))


def report_tails(path):
    samples = {(c, p, b): [] for c in CASES for p in measure.PEERS for b in BUILDS}
    expected = {(block, *key) for block in range(BLOCKS) for key in samples}
    with gzip.open(path, "rt") as source:
        for block, c, p, b, ns in json.load(source):
            expected.remove((block, c, p, b))
            if len(ns) != COUNT or any(type(t) is not int or t < 0 for t in ns):
                raise ValueError("invalid latency samples")
            samples[c, p, b].extend(ns)
    if expected:
        raise ValueError("incomplete tails")
    print("case       API      p50 base/new    p99 base/new (ns, clock included)")
    for c in CASES:
        for p in measure.PEERS:
            runs = [sorted(samples[c, p, b]) for b in BUILDS]
            print(f"{c:10} {p:6}", *(f"{r[(len(r) * pct + 99) // 100 - 1]:7}"
                                     for pct in (50, 99) for r in runs))


def process(stem, cpu):
    long = stem == "long"
    measure.CASES = {k: n * (4 if long else 1) for k, n in CASES.items()}
    measure.MODES = {"cpu": BLOCKS} if long else {"cpu": BLOCKS, "alloc": 2, "ir": 2}
    samples = Path(stem + ".csv")
    tails = Path(stem + "-tails.json.gz")
    if cpu is not None:
        os.sched_setaffinity(0, {cpu})
        capture_tails(tails)
        measure.capture(samples, "trial")
    elif not samples.exists():
        samples = Path(stem + ".csv.gz")
    meta = json.loads(Path(stem + ".json").read_text())
    print("CPU", meta["cpu"], "throttles", meta["cgroup_delta"].get("nr_throttled"))
    measure.report(samples)
    report_tails(tails)
    return meta


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--capture", type=int, metavar="SECOND_CPU")
    mode.add_argument("--results", type=Path, default=HERE / "direct")
    args = parser.parse_args()
    first, second = None, args.capture
    if second is not None:
        allowed = os.sched_getaffinity(0)
        first = max(allowed)
        if second not in allowed - {first}:
            parser.error("choose a different available CPU")
    else:
        os.chdir(args.results)
    a, b = process("paired", first), process("long", second)
    if a["cpu"] == b["cpu"] or a["sha256"] != b["sha256"]:
        raise ValueError("compare the same binaries on distinct CPUs")
