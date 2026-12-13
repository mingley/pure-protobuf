"""Replay generated reads and report the allocation cost of each packed field."""
import argparse
import csv
import gzip
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
for previous in ("packed-nine-20261213", "packed-wide-reads-20261211"):
    sys.path.insert(0, str(HERE.parent / previous))
from measure_reads import measure
from summary import load, summarize
import tails

SHAPES = ("empty", "leading", "trailing", "expanded")
TRACED = [(layout, n) for layout in ("single", "split", "eight", "empty", "leading", "trailing")
          for n in ((16,) if layout == "empty" else (16, 256))]
READS = tuple("read" + layout for layout in SHAPES)
CASES = {
    op + layout + str(n): 20000 if n == 16 else 4000
    for op in ("parse", "read") for layout in SHAPES for n in (16, 256)
}
CASES.update(parseempty1=70000, parseempty2=70000)
SCRIPTS = {
    "segments": HERE.parent / "packed-segments-20261212/segments.py",
    "controls": HERE.parent / "packed-wide-reads-20261211/measure_reads.py",
}


def trace():
    result = {}
    for variant in ("base", "trial"):
        binary = Path("empty", variant + ".alloc")
        records = {}
        for layout, n in TRACED:
            cmd = [binary, "trace", "read" + layout, str(n), "1"]
            records[layout + str(n)] = json.loads(subprocess.check_output(cmd))
        result[variant] = dict(sha256=hashlib.sha256(binary.read_bytes()).hexdigest(), cases=records)
    with open("paths.json", "x") as f:
        json.dump(result, f, separators=(",", ":"))


def check_trace(suites):
    data = load("paths.json")
    allocations = {}
    for suite in {"empty", "segments"}.intersection(suites):
        path = Path(suite, "paired.csv")
        if not path.exists():
            path = path.with_suffix(".csv.gz")
        opener = gzip.open if path.suffix == ".gz" else open
        with opener(path, "rt", newline="") as f:
            for row in csv.DictReader(f):
                if row["peer"] == "pbrs" and row["mode"] == "alloc":
                    allocations[row["variant"], row["case"]] = [
                        int(row[key]) / int(row["iters"]) for key in ("calls", "bytes")
                    ]

    for variant in ("base", "trial"):
        capture = data[variant]
        if load("empty/paired.json")["sha256"][variant + ".alloc"] != capture["sha256"]:
            raise ValueError("allocation trace from another binary")
        print(variant, "per-run [requests, bytes, has parent wire], then first getter [requests, bytes]")
        for layout, n in TRACED:
            case = layout + str(n)
            row = capture["cases"][case]
            count = {"split": 2, "eight": 8, "empty": n, "leading": 2, "trailing": 2}.get(layout, 1)
            total = list(map(sum, zip(*row["steps"], strict=True)))[:2]
            if len(row["steps"]) != count or total != row["parse"]:
                raise ValueError(f"allocation steps differ from generated parse for {case}")
            if layout in SHAPES or "segments" in suites:
                key = "base" if variant == "base" else "new"
                read = [a + b for a, b in zip(total, row["getter"], strict=True)]
                if (allocations[key, "parse" + case] != total or
                        allocations[key, "read" + case] != read):
                    raise ValueError(f"trace and batch allocation counts differ for {case}")
            print(case, row["steps"], row["getter"])


def run_empty(name, path, cpu):
    long = name == "long"
    measure.MODES = {"cpu": 16} if long else {"cpu": 16, "alloc": 2, "ir": 2}
    measure.CASES = {k: v * (4 if long else 1) for k, v in CASES.items()}
    latency = Path(name + "-tails.json.gz")
    if cpu is not None:
        os.sched_setaffinity(0, {cpu})
        data = tails.capture(READS, ".time")
        with gzip.open(latency, "xt") as f:
            json.dump(data, f, separators=(",", ":"))
        measure.capture(path, "trial")
    measure.report(path)
    data, info = load(latency), load(name + ".json")
    if (data["cpu"] != info["cpu"] or
            any(data["sha256"][v] != info["sha256"][v + ".time"] for v in tails.BUILDS)):
        raise ValueError("tail samples from another CPU or binary")
    tails.report(data, READS)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--results", type=Path, default=HERE / "condition")
    mode.add_argument("--capture", type=int, metavar="REPEAT_CPU")
    parser.add_argument("--paths", action="store_true", help="verify allocation steps only")
    parser.add_argument("--suite", choices=("empty", *SCRIPTS))
    args = parser.parse_args()
    cpus = (None, None)
    if args.capture is None:
        os.chdir(args.results)
    else:
        allowed = os.sched_getaffinity(0)
        if args.capture not in allowed - {max(allowed)}:
            parser.error("use a different allowed CPU for the repeat")
        cpus = (max(allowed), args.capture)
    suites = (args.suite,) if args.suite else ("empty", *SCRIPTS)
    if args.paths:
        if args.capture is not None or "empty" not in suites:
            parser.error("--paths needs a saved capture with the empty-field consumer")
        check_trace(suites)
        return
    if args.capture is not None and "empty" in suites:
        trace()
    for suite in suites:
        print(suite, flush=True)
        os.chdir(suite)
        for cpu, name in zip(cpus, ("paired", "long"), strict=True):
            path = Path(name + ".csv")
            if cpu is None and not path.exists():
                path = path.with_suffix(".csv.gz")
            if suite == "empty":
                run_empty(name, path, cpu)
            else:
                cmd = [sys.executable, "-B", SCRIPTS[suite], path]
                if name == "long":
                    cmd += ["--long"]
                if cpu is not None:
                    os.sched_setaffinity(0, {cpu})
                    cmd += ["--capture", "trial"]
                subprocess.run(cmd, check=True)
        a, b = load("paired.json"), load("long.json")
        if a["sha256"] != b["sha256"] or a["cpu"] == b["cpu"]:
            raise ValueError(f"need the same binaries and distinct CPUs for {suite}")
        print("Throttle events", a["cgroup_delta"]["nr_throttled"], b["cgroup_delta"]["nr_throttled"])
        os.chdir("..")
    if "empty" in suites:
        check_trace(suites)
        summarize(("empty",))
    if others := tuple(s for s in suites if s != "empty"):
        summarize(others)


if __name__ == "__main__":
    main()
