"""Compare pbrs revisions on PK-19f's shuffled ID paths. The main run includes Prost."""
from collections import defaultdict
import gzip
import hashlib
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess
import sys

LINKS = ("normal", "shuffled")
OPERATIONS = ("encode", "encoderef", "copy", "copyref", "read", "typed")
SEEDS = (279, 1193, 8887)
CASES = [(link, op, seed) for link in LINKS for op in OPERATIONS for seed in SEEDS]
BLOCKS = 16


def capture(other):
    cpu = max(os.sched_getaffinity(0))
    if other not in os.sched_getaffinity(0) - {cpu}:
        raise ValueError("select a second available CPU")
    paths = [f"{rev}.{link}.time" for rev in ("base", "trial") for link in LINKS]
    hashes = {p: hashlib.sha256(Path(p).read_bytes()).hexdigest() for p in paths}
    rows = []
    for core, n in ((cpu, 500_000), (other, 2_000_000)):
        os.sched_setaffinity(0, {core})
        for block in range(BLOCKS):
            order = list(CASES)
            random.Random(314 + block // 2).shuffle(order)
            for i, (link, op, seed) in enumerate(order):
                versions = ("trial", "base") if (block + i) % 2 else ("base", "trial")
                for rev in versions:
                    cmd = [f"./{rev}.{link}.time", "pbrs", op, str(seed), str(n)]
                    cpu_ns, wall_ns, *_ = subprocess.check_output(cmd, text=True).split(",")
                    rows.append([core, n, link, op, seed, block, rev, int(cpu_ns), int(wall_ns)])
    with gzip.GzipFile("fresh.json.gz", "xb", mtime=0) as out:
        out.write(json.dumps(dict(hashes=hashes, rows=rows), separators=(",", ":")).encode())


def report():
    with gzip.open("fresh.json.gz") as f:
        data = json.load(f)
    expected = {f"{rev}.{link}.time" for rev in ("base", "trial") for link in LINKS}
    if set(data["hashes"]) != expected or len(set(data["hashes"].values())) != 4:
        raise ValueError("expected four distinct binaries")
    samples = {}
    cores = set()
    for cpu, n, link, op, seed, block, rev, cpu_ns, wall_ns in data["rows"]:
        key = (cpu, n, link, op, seed, block, rev)
        if key in samples or min(cpu_ns, wall_ns) <= 0:
            raise ValueError(key)
        cores.add((cpu, n))
        samples[key] = (cpu_ns, wall_ns)
    if len(cores) != 2 or len({c for c, _ in cores}) != 2 or {n for _, n in cores} != {500_000, 2_000_000}:
        raise ValueError("expected two CPU windows")
    ratios = defaultdict(list)
    for core in sorted(cores):
        for case in CASES:
            pairs = []
            for block in range(BLOCKS):
                a, b = [samples.pop((*core, *case, block, rev)) for rev in ("base", "trial")]
                pairs.append([x / y for x, y in zip(a, b)])
            pair = list(map(median, zip(*pairs)))
            ratios[case[1]].append(pair)
            print(*core, *case, *(f"{v:.4f}" for v in pair))
    if samples:
        raise ValueError("unexpected rows")
    print("Parent / trial ranges across 12 paired medians, CPU then elapsed")
    for op, obs in ratios.items():
        print(op, *(f"{min(v):.4f}–{max(v):.4f}" for v in zip(*obs)))


if __name__ == "__main__":
    if len(sys.argv) == 2:
        capture(int(sys.argv[1]))
    report()
