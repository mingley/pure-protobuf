"""Sweep the number of distinct warmed messages on the unchanged public writer."""
import argparse
import os
import random
from pathlib import Path
from statistics import median

from timing import here, collect
from report import BUILDS, load

COUNTS = (2048, 3072, 4096, 6144, 8192)
CASES = ("sharereuse2", "sharekeyedgereuse2", "sharevalueedgereuse2", "sharevalueoverreuse2")
KEYS = [f"{link}/{case}/{n}" for link in BUILDS for case in CASES for n in COUNTS]


def record(cpus):
    if len(set(cpus)) != 2 or not set(cpus) <= os.sched_getaffinity(0):
        raise SystemExit("select two distinct available CPUs")
    rows = {key: [] for key in KEYS}
    hashes = {}
    before = collect.throttled()
    for link, cpu in zip(BUILDS, cpus, strict=True):
        os.sched_setaffinity(0, {cpu})
        folder = Path("base") / link
        hashes[link] = collect.hashes_at(folder)
        for block in range(collect.BLOCKS):
            rng = random.Random(1843 + block // 2)
            keys = [key for key in KEYS if key.startswith(link + "/")]
            rng.shuffle(keys)
            for key in keys:
                _, case, n = key.split("/")
                pair = {}
                peers = rng.sample(collect.PEERS, 2)
                for peer in peers[::-1 if block % 2 else 1]:
                    args = collect.args(f"{case}/{peer}/rpc")
                    cpu_ns, wall_ns, x, y = collect.output([folder / "field.time", *args, n]).split(",")
                    if x or y:
                        raise ValueError("instrumented executable")
                    pair[peer] = [int(cpu_ns), int(wall_ns)]
                rows[key].append(pair)
    events = None if before is None else collect.throttled() - before
    collect.save("batch", sha256=hashes, cpus=cpus, throttled=events, rows=rows)


def report(root):
    data = load(root / "batch.json.gz")
    hashes = {link: load(root / "base" / link / "work.json.gz")["sha256"] for link in BUILDS}
    if (data["sha256"] != hashes or data["rows"].keys() != set(KEYS)
            or len(set(data["cpus"])) != 2):
        raise ValueError("mismatched builds, CPUs or case set")
    print("CPUs", data["cpus"], "throttle events", data["throttled"])
    print("Prost / current pbrs, CPU and elapsed ranges across both links")
    print("messages", *CASES)
    for n in COUNTS:
        cells = []
        for case in CASES:
            ratios = []
            for link in BUILDS:
                pairs = data["rows"][f"{link}/{case}/{n}"]
                if len(pairs) != collect.BLOCKS or any(
                    row.keys() != set(collect.PEERS) or any(
                        len(times) != 2 or min(times) <= 0 for times in row.values())
                    for row in pairs
                ):
                    raise ValueError(f"incomplete timing at {case}/{n}")
                for clock in (0, 1):
                    ratios.append(median(row["prost"][clock]/row["pbrs"][clock] for row in pairs))
            cells.append(f"{min(ratios):.3f}–{max(ratios):.3f}")
        print(n, *cells)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--collect", nargs=2, type=int)
    parser.add_argument("--results", type=Path, default=here)
    args = parser.parse_args()
    if args.collect:
        record(args.collect)
    else:
        report(args.results)
