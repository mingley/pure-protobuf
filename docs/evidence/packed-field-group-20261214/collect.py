"""Collect the matched field-6 measurements in an isolated build directory."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import gzip
import hashlib
import json
import os
from pathlib import Path
import random
import re
import subprocess

BLOCKS, SAMPLES = 16, 64
PEERS = ("pbrs", "prost")
SHAPES = ("rpc", "ids")
BASE = "fadf9edbea8b6a7fc705a0d350c2ab9a80993f5c"
# Each operation runs once for each owner. The populated control only fits Rpc32.
OPERATIONS = dict(parse=60000, read=48000, cached=200000, readedit=20000, cycle=20000)
CASES = {owner + op + str(n): count
         for owner in ("", "share")
         for op, count in OPERATIONS.items() for n in (0, 1, 4)}
for owner in ("", "share"):
    for op, count in dict(presentread0=48000, splitread16=10000, fullforward16=5500).items():
        CASES[owner + op] = count


# A packed field before a bytes sibling. Match the total frame size exactly.
for n in (1, 2, 3):
    for group in ("edge", "over"):
        CASES[f"share{group}parse{n}"] = 15000
    CASES[f"shareoverread{n}"] = 15000
    CASES[f"shareovercycle{n}"] = 8000
    CASES[f"sharelargeparse{n}"] = 600
CASES.update(shareoverforward1=8000, sharelargeforward2=400, overread1=12000,
             shareparse2=40000, shareread2=40000)


def shapes(case):
    rpc_only = any(word in case for word in ("full", "edge", "over", "large"))
    return ("rpc",) if rpc_only else SHAPES


def cells(case):
    return [f"{case}/{peer}/{shape}" for peer in PEERS for shape in shapes(case)]


def args(key):
    case, peer, shape = key.split("/")
    op, size = re.fullmatch(r"([a-z]+)([0-9]+)", case).groups()
    return [peer, shape, op, size]


def output(cmd):
    return subprocess.check_output(cmd, text=True).strip()


def profile(key):
    call = args(key)
    allocations = []
    instructions = []
    file = Path(key.replace("/", "-") + ".ir")
    for n in (500, 1000):
        row = output(["./field.alloc", *call, str(n)]).split(",")
        allocations.append(list(map(int, row[2:])))
        output(["valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
                "--toggle-collect=packed_window", "--callgrind-out-file=" + str(file),
                "./field.time", *call, str(n)])
        raw = file.read_text()
        total = int(re.search(r"^totals: (\d+)$", raw, re.M)[1])
        if f"summary: {total}\n" not in raw or "packed_window" not in raw:
            raise ValueError(f"incomplete Callgrind window for {key}")
        instructions.append(total)
    return key, [allocations, instructions]


def hashes_at(prefix="./"):
    return {name: hashlib.sha256((Path(prefix) / name).read_bytes()).hexdigest()
            for name in ("field.time", "field.alloc")}


def save(name, **data):
    with gzip.open(name + ".json.gz", "xt", compresslevel=9) as f:
        json.dump(dict(base=BASE, **data), f, separators=(",", ":"))
        f.write("\n")


def throttled():
    stats = Path("/sys/fs/cgroup/cpu.stat")
    if stats.exists():
        return int(dict(line.split() for line in stats.read_text().splitlines())["nr_throttled"])
    return None


def sample(cpu, scale):
    os.sched_setaffinity(0, {cpu})
    builds = {"old": "old/", "new": "./"}
    binaries = {name: hashes_at(prefix) for name, prefix in builds.items()}
    rows = {name + "/" + key: [] for case in CASES for key in cells(case) for name in builds}
    timer = []
    before = throttled()
    for block in range(BLOCKS):
        # Reverse the same randomized four-way order on the second block of each pair.
        rng = random.Random(8261 + block // 2)
        cases = list(CASES)
        rng.shuffle(cases)
        for case in cases:
            keys = cells(case)
            rng.shuffle(keys)
            orders = [(key, rng.sample(list(builds), 2)) for key in keys]
            for key, order in orders[::1 if block % 2 else -1]:
                for name in order[::1 if block % 2 else -1]:
                    cmd = [builds[name] + "field.time", *args(key)]
                    count = CASES[case] * scale
                    cpu_ns, wall_ns, x, y = output([*cmd, str(count)]).split(",")
                    if x or y:
                        raise ValueError("instrumented timing build")
                    latency = output([*cmd, str(SAMPLES), "tails"])
                    rows[name + "/" + key].append([count, int(cpu_ns), int(wall_ns), list(map(int, latency.split()))])
        clock = output(["./field.time", "clock", "rpc", "read", "0", str(SAMPLES), "tails"])
        timer.extend(map(int, clock.split()))
    delta = None if before is None else throttled() - before
    save("paired" if scale == 1 else "long", cpu=cpu, scale=scale, rows=rows,
         sha256=binaries, timer=timer, throttled=delta)
    print(f"CPU {cpu}, scale {scale}, throttle events {delta}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--profile", action="store_true", help="measure allocations and Callgrind Ir")
    group.add_argument("--cpus", type=int, nargs=2, metavar=("FIRST", "SECOND"))
    options = parser.parse_args()
    if options.profile:
        keys = [key for case in CASES for key in cells(case)]
        with ThreadPoolExecutor(max_workers=2) as pool:
            save("work", rows=dict(pool.map(profile, keys)), sha256=hashes_at(),
                 layout=output(["./field.time", "check"]))
    else:
        if len(set(options.cpus)) != 2 or not set(options.cpus) <= os.sched_getaffinity(0):
            parser.error("choose two different available CPUs")
        for cpu, scale in zip(options.cpus, (1, 4)):
            sample(cpu, scale)


if __name__ == "__main__":
    main()
