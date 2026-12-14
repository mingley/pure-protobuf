"""Measure and replay borrowed and shared inputs in two generated consumers."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent
for group in ("packed-construction-20261211", "packed-nine-20261213"):
    sys.path.insert(0, str(HERE.parent / group))
import measure
import tails
from summary import load, summarize

# A suffix counts bytes in the sibling for Batch. Other suffixes count IDs
# (or empty runs for fullsend) in the previous Rpc32 comparison.
TARGET = dict(batchparse65536=256, batchemptyparse65536=256, batchread65536=256,
              batchforward65536=192, batchedit65536=192, batchcycle65536=144,
              batchsplitread65536=256, batchparse4096=2400, batchread4096=2400)
OTHER = dict(batchclone65536=384, batchreverseparse65536=256, batchreverseread65536=256,
             batchwideparse65536=256, batchshareparse65536=256, batchshareread65536=256,
             batchbodyparse65536=1200, batchbodyread65536=240, batchtimesparse4096=1200,
             batchtimesread4096=1200, batchparse128=12000, batchread128=12000)
RPC = dict(read1=48000, read4=48000, read16=32000, read256=6000, fullsend1=6000,
           split256=4000, mixed16=8000, fullmixed16=5000, sharemixed16=8000,
           sharesplit256=4000, shareread1=36000, fullforward16=5500,
           fulledit16=5000, fullsharecycle16=5000)
CASES = TARGET | OTHER | RPC
READS = tuple(re.sub(r"(\d+)$", r"_\1", k) for k in CASES)
tails.N = 256


def profile(build):
    names = [build + "." + ext for ext in ("time", "alloc")]
    hashes = {p: hashlib.sha256(Path(p).read_bytes()).hexdigest() for p in names}
    data = {}
    for case in CASES:
        op, n = re.fullmatch(r"([a-z]+)([0-9]+)", case).groups()
        # Keep the large repeated-field decoder affordable under Valgrind.
        window = 8 if case.startswith("batch") else 500
        for peer in measure.PEERS:
            cmd = [peer, op, n]
            allocations, counts = [], []
            for iters in (window, window * 2):
                line = subprocess.check_output(["./" + names[1], *cmd, "500"], text=True)
                allocations.append(list(map(int, line.strip().split(",")[2:])))
                subprocess.run(["valgrind", "--quiet", "--tool=callgrind",
                                "--collect-atstart=no", "--toggle-collect=packed_window",
                                "--callgrind-out-file=last.ir", "./" + names[0], *cmd,
                                str(iters)], stdout=subprocess.DEVNULL, check=True)
                raw = Path("last.ir").read_text()
                total = int(re.search(r"^totals: (\d+)$", raw, re.M)[1])
                if f"summary: {total}\n" not in raw or "packed_window" not in raw:
                    raise ValueError("incomplete profile")
                counts.append(total)
            data[peer + "/" + case] = [window, counts, allocations]
    with Path(build + "-work.json").open("x") as f:
        json.dump(dict(sha256=hashes, rows=data), f, indent=1)
        f.write("\n")


def work(build, where=Path(".")):
    data = load(where / (build + "-work.json"))
    values = {}
    for case in CASES:
        for peer in measure.PEERS:
            key = peer + "/" + case
            n, (a, b), (first, second) = data["rows"].pop(key)
            if n != (8 if case.startswith("batch") else 500) or not b > a > 0:
                raise ValueError(key)
            if len(first) != 2 or first != second or min(first) < 0:
                raise ValueError(key)
            values[key] = [(b - a) / n, first[0] / 500, first[1] / 500]
    if data["rows"]:
        raise ValueError("unexpected work measurements")
    return values, data["sha256"]


def compare(folder=Path(".")):
    base, before = work("base")
    trial, after = work("trial", folder)
    print("case                         Ir old/new   calls old/new   bytes old/new   Ir change %")
    worse = []
    for key, (a, b, c) in base.items():
        x, y, z = trial[key]
        print(f"{key:28} {a:g}/{x:g}   {b:g}/{y:g}   {c:g}/{z:g}   {100*(x/a-1):+.3f}")
        if key.startswith("pbrs/") and (x > a * 1.01 or y > b * 1.01 or z > c * 1.01):
            worse.append(key)
    print("Over 1% more work:", worse)
    return before | after


def timings(name, cpu, hashes):
    measure.MODES = {"cpu": 16}
    measure.CASES = {k: n * (4 if name == "long" else 1) for k, n in CASES.items()}
    latency = Path(name + "-tails.json.gz")
    samples = Path(name + ".csv")
    if cpu is not None:
        os.sched_setaffinity(0, {cpu})
        with gzip.open(latency, "xt") as f:
            json.dump(tails.capture(READS, ".time"), f, separators=(",", ":"))
        measure.capture(samples, "trial")
    elif not samples.exists():
        samples = Path(name + ".csv.gz")
    measure.report(samples)
    timed, meta = load(latency), load(name + ".json")
    if (meta["sha256"] != hashes or timed["cpu"] != meta["cpu"] or
            any(timed["sha256"][b] != hashes[b + ".time"] for b in tails.BUILDS)):
        raise ValueError("inconsistent machines or binaries")
    tails.report(timed, READS)
    return meta


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--profile", choices=tails.BUILDS)
    mode.add_argument("--work", action="store_true")
    mode.add_argument("--variant", choices=("static", "extended"))
    mode.add_argument("--capture", type=int, metavar="SECOND_CPU")
    mode.add_argument("--results", type=Path)
    args = parser.parse_args()
    if args.profile:
        return profile(args.profile)
    if args.variant:
        os.chdir(HERE)
        compare(Path(args.variant))
        return
    if args.work:
        compare()
        return
    a, b = None, args.capture
    if b is None:
        os.chdir(args.results or HERE)
    else:
        allowed = os.sched_getaffinity(0)
        a = max(allowed)
        if b not in allowed - {a}:
            parser.error("choose a second available CPU")
    hashes = compare()
    first, second = timings("paired", a, hashes), timings("long", b, hashes)
    if first["cpu"] == second["cpu"]:
        raise ValueError("expected two CPUs")
    print("Throttle events", *(m["cgroup_delta"]["nr_throttled"] for m in (first, second)))
    summarize((".",))


if __name__ == "__main__":
    main()
