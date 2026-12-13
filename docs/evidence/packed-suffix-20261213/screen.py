"""Compare a zero-based suffix loop using the pinned generated consumers."""
import argparse
import csv
import gzip
import json
import os
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
for study in ("packed-wide-reads-20261211", "packed-nine-20261213"):
    sys.path.insert(0, str(HERE.parent / study))
from measure_reads import measure
from summary import load, summarize
import tails

# The same consumer and six cases as the earlier width-order experiment.
ORDERS = ("readnine", "readsix", "readlarge", "readrange", "readfront", "readback")
SUITES = {
    "switch": {name + "256": 3000 for name in ORDERS},
    "controls": dict(readlarge2=60000, readlarge16=22000, readnegative1=70000,
                     readones256=25000, readpairs256=20000, readmixed256=10000),
    "segments": {f"read{layout}{n}": 20000 if n == 16 else 4000
                 for layout in ("single", "split", "eight") for n in (16, 256)},
}


def run(suite, cases, name, cpu):
    long = name == "long"
    measure.MODES = {"cpu": 16} if long else {"cpu": 16, "alloc": 2, "ir": 2}
    measure.CASES = {k: v * (4 if long else 1) for k, v in cases.items()}
    path = Path(name + ".csv")
    latency = Path(name + "-tails.json.gz")
    if cpu is not None:
        os.sched_setaffinity(0, {cpu})
        if suite == "switch":
            data = tails.capture(ORDERS, ".time")
            with gzip.open(latency, "xt") as f:
                json.dump(data, f, separators=(",", ":"))
        measure.capture(path, "trial")
    elif not path.exists():
        path = Path(name + ".csv.gz")
    profile = load(name + ".json")
    measure.report(path)
    if suite == "switch":
        data = load(latency)
        if (data["cpu"] != profile["cpu"] or
                any(data["sha256"][v] != profile["sha256"][v + ".time"] for v in tails.BUILDS)):
            raise ValueError("latency and batch captures differ")
        tails.report(data, ORDERS)
    return profile


def check_calls(profiles):
    traces = load("exposure.json")
    expected = dict(readsingle16=1, readsingle256=1, readsplit16=2,
                    readsplit256=2, readeight16=0, readeight256=8)
    for folder, hashes in zip((".", "direct"), profiles, strict=True):
        path = Path(folder, "segments", "paired.csv")
        if not path.exists():
            path = path.with_suffix(".csv.gz")
        opener = gzip.open if path.suffix == ".gz" else open
        with opener(path, "rt", newline="") as f:
            counts = {(row["case"], row["variant"]): int(row["ir"]) for row in csv.DictReader(f)
                      if row["mode"] == "ir" and row["peer"] == "pbrs" and row["iters"] == "1000"}
        for variant, binary in (("base", "base.time"), ("new", "trial.time")):
            name = Path("." if variant == "base" else folder, "segments", binary)
            trace = traces[str(name)]
            if trace["sha256"] != hashes["segments"][binary]:
                raise ValueError(f"trace from another binary for {name}")
            for case in SUITES["segments"]:
                row = trace["cases"][case]
                if row["ir"] != counts[case, variant]:
                    raise ValueError(f"instruction counts differ for {case} in {name}")
                if row["calls"] != expected[case] * 1000:
                    raise ValueError(f"unexpected bulk call count for {case} in {name}")
    print("Verified bulk calls per read across all builds", expected)


def screen(cpus):
    hashes = {}
    for suite, cases in SUITES.items():
        os.chdir(suite)
        print(suite, flush=True)
        a = run(suite, cases, "paired", cpus[0])
        b = run(suite, cases, "long", cpus[1])
        if a["cpu"] == b["cpu"] or a["sha256"] != b["sha256"]:
            raise ValueError("expected two CPUs and the same binaries")
        hashes[suite] = a["sha256"]
        print("Throttle events", *(m["cgroup_delta"]["nr_throttled"] for m in (a, b)))
        os.chdir("..")
    summarize(tuple(SUITES))
    return hashes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--capture", type=int, metavar="REPEAT_CPU",
                      help="measure a new pair of builds in this directory")
    mode.add_argument("--results", type=Path, default=HERE,
                      help="check both experiments, defaulting to the archived results")
    args = parser.parse_args()
    if args.capture is not None:
        allowed = os.sched_getaffinity(0)
        if args.capture not in allowed - {max(allowed)}:
            parser.error("choose an allowed CPU other than the highest numbered one")
        screen((max(allowed), args.capture))
        return

    root = args.results.resolve()
    profiles = []
    for directory in (root, root / "direct"):
        os.chdir(directory)
        print("Direct return" if directory != root else "Caller adds the offset")
        profiles.append(screen((None, None)))
    os.chdir(root)
    for suite in SUITES:
        for binary in ("base.time", "base.alloc"):
            if profiles[0][suite][binary] != profiles[1][suite][binary]:
                raise ValueError(f"base changed for {suite}/{binary}")
    check_calls(profiles)


if __name__ == "__main__":
    main()
