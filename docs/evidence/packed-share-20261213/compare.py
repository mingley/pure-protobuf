"""Compare a full read on slices and cloned Bytes, with a separate owner lifetime check."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
for previous in ("packed-nine-20261213", "packed-construction-20261211"):
    sys.path.insert(0, str(HERE.parent / previous))
import measure
from summary import load, summarize
import tails

READS = tuple(mode + layout for mode in ("slice", "share") for layout in ("single", "split", "eight"))
CASES = {k + str(n): 20000 if n == 16 else 4000 for k in READS for n in (16, 256)}
CASES.update(frame1024=1500, frame1025=1500)
SIZES = (1024, 1025, 65536)


def owners():
    result = {}
    for build in tails.BUILDS:
        exe = "./" + build + ".time"
        result[build] = {
            "sha256": hashlib.sha256(Path(exe).read_bytes()).hexdigest(),
            "live": {str(n): json.loads(subprocess.check_output(
                [exe, "owner", "frame", str(n), "1"])) for n in SIZES},
        }
    return result


def process(name, cpu):
    long = name == "long"
    measure.CASES = {k: v * (4 if long else 1) for k, v in CASES.items()}
    measure.MODES = {"cpu": 16} if long else {"cpu": 16, "ir": 2, "alloc": 2}
    latency = Path(name + "-tails.json.gz")
    samples = Path(name + ".csv")
    if cpu is not None:
        os.sched_setaffinity(0, {cpu})
        timings = tails.capture(READS, ".time")
        with gzip.open(latency, "xt") as f:
            json.dump(timings, f, separators=(",", ":"))
        measure.capture(samples, "trial")
    elif not samples.exists():
        samples = Path(name + ".csv.gz")
    measure.report(samples)
    timed = load(latency)
    meta = load(name + ".json")
    if (timed["cpu"] != meta["cpu"] or
            any(timed["sha256"][b] != meta["sha256"][b + ".time"] for b in tails.BUILDS)):
        raise ValueError("different CPUs or executables for latency and batch results")
    tails.report(timed, READS)
    return meta


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--results", type=Path, default=HERE)
    group.add_argument("--capture", type=int, metavar="REPEAT_CPU")
    args = parser.parse_args()
    cpus = (None, None)
    if args.capture is None:
        os.chdir(args.results)
    else:
        allowed = os.sched_getaffinity(0)
        if args.capture not in allowed - {max(allowed)}:
            parser.error("choose a second allowed CPU")
        cpus = (max(allowed), args.capture)
        with open("owners.json", "x") as f:
            json.dump(owners(), f, indent=2)
            f.write("\n")
    probe = load("owners.json")
    observed = {b: probe[b]["live"] for b in tails.BUILDS}
    expected = {b: {str(n): [b == "base" or n == 1024] * 2 for n in SIZES} for b in tails.BUILDS}
    flags = (x for sizes in observed.values() for pair in sizes.values() for x in pair)
    if observed != expected or any(type(x) is not bool for x in flags):
        raise ValueError(f"unexpected live owners after parse and read: {observed}")
    print("Live owners after parse and read", observed, flush=True)
    a = process("paired", cpus[0])
    if any(probe[build]["sha256"] != a["sha256"][build + ".time"] for build in tails.BUILDS):
        raise ValueError("owner probe used different executables")
    b = process("long", cpus[1])
    if a["cpu"] == b["cpu"] or a["sha256"] != b["sha256"]:
        raise ValueError("need distinct CPUs and identical binaries")
    print("Throttle events", a["cgroup_delta"]["nr_throttled"], b["cgroup_delta"]["nr_throttled"])
    summarize((".",))


if __name__ == "__main__":
    main()
