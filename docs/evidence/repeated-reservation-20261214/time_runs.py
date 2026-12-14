"""Same-CPU, randomized four-way timing comparisons with order reversals."""
import argparse
from collections import Counter
import os
from pathlib import Path
import random

from measure import CORE, LINKS, TIMED, collect

BUILDS = ("base", "bounded")
VARIANTS = [(b, peer) for b in BUILDS for peer in collect.PEERS]
TAILS = [(c, op) for c in CORE if not c.endswith("4") for op in ("read", "write")]
SAMPLES = 4096


def key(c, op, b, peer):
    return f"{c}/{op}/{b}/{peer}"


def keys(cells):
    return [key(*cell, *variant) for cell in cells for variant in VARIANTS]


def iterations(case):
    return 1024 if case.endswith("256") else SAMPLES


def histogram(cmd):
    return sorted(Counter(map(int, collect.output([*cmd, "tails"]).split())).items())


def record(link, cpu, swap):
    os.sched_setaffinity(0, {cpu})
    paths = {b: Path(b) / link for b in BUILDS}
    hashes = {b: collect.hashes_at(path) for b, path in paths.items()}
    rows = {name: [] for name in keys(TIMED)}
    tails = {name: [] for name in keys(TAILS)}
    clocks = []
    before = collect.throttled()
    for block in range(collect.BLOCKS):
        rng = random.Random((7789 if swap else 7701) + block // 2)
        order = list(TIMED)
        rng.shuffle(order)
        for c, op in order:
            sequence = rng.sample(VARIANTS, len(VARIANTS))
            for b, peer in sequence[::-1 if block % 2 else 1]:
                name = key(c, op, b, peer)
                args = collect.args(f"{c}/{peer}/{op}")
                cmd = [paths[b] / "field.time", *args, str(iterations(c))]
                cpu_ns, wall_ns, x, y = collect.output(cmd).split(",")
                if x or y:
                    raise ValueError("timing executable contains allocation counters")
                rows[name].append([int(cpu_ns), int(wall_ns)])
                if block < 2 and name in tails:
                    tails[name].append(histogram(cmd))
        if block < 2:
            clocks.append(histogram([paths["base"] / "field.time", "clock", "read",
                                     "sharestringonly", "1", str(SAMPLES)]))
    delta = None if before is None else collect.throttled() - before
    label = "swap" if swap else "times"
    collect.save(f"{label}-{link}", rows=rows, tails=tails, clocks=clocks, cpu=cpu,
                 throttled=delta, sha256=hashes, iterations={c: iterations(c) for c, _ in TIMED})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cpus", nargs=2, type=int)
    parser.add_argument("--swap", action="store_true")
    args = parser.parse_args()
    for link, cpu in zip(LINKS, args.cpus, strict=True):
        record(link, cpu, args.swap)
