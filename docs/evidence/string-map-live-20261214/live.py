"""Compare a fixed number of writes across distinct message counts."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import random
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-field-group-20261214"))
import collect

collect.BASE = "6179781db16cd10036a5fbd4038fd3ea88e51856"
from report import load

LINKS = ("old", "new")
WRITES = 8192
LIVE = (1, 512, 2048, WRITES)
WITH_WARMUP = WRITES + 2048
SHORT, LONG = "share", "sharevalueedge"
OUTPUT = [f"{name}reuse2" for name in (
    SHORT, "shareinline", "sharewindow", "sharekeyedge", LONG, "sharevalueover",
    "sharehigh", "sharehighvalueedge", "sharehighvalueover", "distinctvalueedge"
)]
PARSE = [f"{name}reuse2" for name in (SHORT, "shareinline", "sharewindow", LONG, "sharevalueover")]
PARSE += [f"sharereuse{n}" for n in (0, 1, 4, 16)]
PROFILES = [(case, "parse") for case in PARSE]
PROFILES += [(case, "512") for case in (OUTPUT[0], OUTPUT[4], OUTPUT[7])]
CELLS = [(case, str(live)) for case in OUTPUT for live in LIVE] + PROFILES[:len(PARSE)]
TAILS = {(case, str(n)) for case in (OUTPUT[0], OUTPUT[4], OUTPUT[5], OUTPUT[7])
         for n in (1, WRITES)}


def key(case, n, peer):
    return f"{case}/{peer}/{n}"


def profile():
    keys = [key(case, n, peer) for case, n in PROFILES for peer in collect.PEERS]
    with ThreadPoolExecutor(max_workers=2) as pool:
        collect.save("work", rows=dict(pool.map(collect.profile, keys)),
                     sha256=collect.hashes_at(), layout=collect.output(["./field.time", "check"]))


def sample(cpu, retained=False):
    os.sched_setaffinity(0, {cpu})
    measurements = [(case, str(WITH_WARMUP)) for case in OUTPUT] if retained else CELLS
    rows = {key(case, n, peer): [] for case, n in measurements for peer in collect.PEERS}
    tail_cases = [] if retained else sorted(TAILS)
    tails = {key(case, n, peer): [] for case, n in tail_cases for peer in collect.PEERS}
    clocks = []
    before = collect.throttled()
    for block in range(collect.BLOCKS):
        rng = random.Random(91706 + block // 2)
        order = list(measurements)
        rng.shuffle(order)
        for case, n in order:
            peers = rng.sample(collect.PEERS, 2)
            for peer in peers[::-1 if block % 2 else 1]:
                name = key(case, n, peer)
                command = ["./field.time", *collect.args(name), str(WRITES)]
                cpu_ns, wall_ns, x, y = collect.output(command).split(",")
                if x or y:
                    raise ValueError("instrumented executable")
                rows[name].append([int(cpu_ns), int(wall_ns)])
                if block < 2 and name in tails:
                    tails[name].append(histogram(command))
        if block < 2:
            clocks.append(histogram(["./field.time", "clock", "1", "read", "0", str(WRITES)]))
    delta = None if before is None else collect.throttled() - before
    collect.save("retained" if retained else "times", rows=rows, tails=tails, clocks=clocks, cpu=cpu, throttled=delta,
                 writes=WRITES, sha256=collect.hashes_at())
    print(f"CPU {cpu}, throttle events {delta}")


def histogram(command):
    # Retain every count at the clock's native nanosecond resolution.
    return sorted(Counter(map(int, collect.output([*command, "tails"]).split())).items())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--profile", action="store_true")
    mode.add_argument("--cpu", type=int)
    mode.add_argument("--retained-cpu", type=int)
    parser.add_argument("--results", type=Path, default=HERE)
    parser.add_argument("--case", choices=OUTPUT)
    args = parser.parse_args()
    if args.profile:
        profile()
    elif args.cpu is not None:
        sample(args.cpu)
    elif args.retained_cpu is not None:
        sample(args.retained_cpu, retained=True)
    else:
        from compare import show
        show(args.results, args.case)
