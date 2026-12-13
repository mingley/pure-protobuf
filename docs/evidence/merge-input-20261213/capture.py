"""Capture generated consumers on Linux. Run from a scratch directory."""
import argparse
from collections import Counter
import gzip
import hashlib
import json
import os
from pathlib import Path
import random
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "packed-construction-20261211"))
import measure

LINKS = ("normal", "shuffled")
SEEDS = (279, 1193, 8887)
BASE_MODES = ("encode", "read", "relay", "fresh", "split")
BLOCKS, N = 16, 1024
COPY_WRITES = ("encode", "copy", "quietencode", "quietcopy")
COPY_MODES = tuple(mode + suffix for mode in COPY_WRITES for suffix in ("", "ref")) + ("read",)
CLOCKS = [(link, 279, "clock", "clock") for link in LINKS]


def select_modes():
    parser = argparse.ArgumentParser()
    parser.add_argument("--copy", action="store_true", help="use the PK-19f control matrix")
    return COPY_MODES if parser.parse_args().copy else BASE_MODES


def cases_for(modes):
    return [(link, seed, peer, mode)
            for link in LINKS for seed in SEEDS
            for peer in ("pbrs", "prost")
            for mode in modes + (("typed",) if peer == "pbrs" else ())]


def key(case):
    return "/".join(map(str, case))


def command(case, n):
    link, seed, peer, mode = case
    return ["./" + link + ".time", peer, mode, str(seed), str(n)]


def audit(case):
    # After 2048 warmups, each prefix leaves a different final row.
    for n in range(1, 101):
        subprocess.run(command(case, n), check=True, stdout=subprocess.DEVNULL)
    link, seed, peer, mode = case
    args = link, peer, mode + str(seed)
    _, _, _, calls, size, _ = measure.sample(*args, "alloc", 0)
    ir = [measure.sample(*args, "ir", block)[-1] for block in (0, 1)]
    return dict(ir=ir, calls=int(calls), bytes=int(size))


def capture(cpu, iters, counters, cases):
    os.sched_setaffinity(0, {cpu})
    files = [f"{link}.{mode}" for link in LINKS for mode in ("time", "alloc")]
    hashes = {name: hashlib.sha256(Path(name).read_bytes()).hexdigest() for name in files}
    measure.CASES = {mode + str(seed): iters for _, seed, _, mode in cases}
    rows = {key(c): dict(times=[], latency=[]) for c in cases + CLOCKS}
    if counters:
        print("Checking prefixes and collecting counters", flush=True)
        for case in cases:
            rows[key(case)].update(audit(case))
    before = measure.cgroup()
    for timing in ("cpu", "latency"):
        print(cpu, timing, flush=True)
        for block in range(BLOCKS):
            order = cases.copy() if timing == "cpu" else cases + CLOCKS
            random.Random(717 + block // 2).shuffle(order)
            if block % 2:
                order.reverse()
            for case in order:
                row = rows[key(case)]
                if timing == "cpu":
                    link, seed, peer, mode = case
                    result = measure.sample(link, peer, mode + str(seed), "cpu", block)
                    row["times"].append(list(map(int, result[1:3])))
                else:
                    output = subprocess.check_output(command(case, N) + ["tails"])
                    counts = Counter(map(int, output.splitlines()))
                    row["latency"].append(sorted(counts.items()))
    delta = {k: v - before[k] for k, v in measure.cgroup().items()}
    return dict(cpu=cpu, iters=iters, sha256=hashes, cgroup_delta=delta, rows=rows)


if __name__ == "__main__":
    cases = cases_for(select_modes())
    available = os.sched_getaffinity(0)
    other = int(os.environ["REPEAT_CPU"])
    if other not in available - {max(available)}:
        sys.exit("choose a second CPU other than the highest allowed one")
    for file, cpu, n in [("short", max(available), 500_000), ("long", other, 2_000_000)]:
        result = capture(cpu, n, file == "short", cases)
        with gzip.GzipFile(file + ".json.gz", mode="xb", mtime=0) as f:
            f.write(json.dumps(result, separators=(",", ":")).encode())
