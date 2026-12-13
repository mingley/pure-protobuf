"""Capture a generated merge diagnostic in scratch, or validate saved results."""
import argparse
import csv
import gzip
import hashlib
import json
from pathlib import Path
from statistics import median
import sys

prior = Path(__file__).resolve().parent.parent
sys.path[:0] = [str(prior / "packed-construction-20261211"), str(prior / "packed-nine-20261213")]
import measure
import tails
from summary import load, summarize

measure.CASES = {
    mode + str(n): 500_000 if n in (0, 1) else 250_000
    for mode in ("typed", "reuse", "wire") for n in (1, 6, 2, 0)
}


def snapshot(name):
    """Freeze the exact binary, instruction cost and allocator counters per merge."""
    result = {"sha256": {
        path.name: hashlib.sha256(path.read_bytes()).hexdigest()
        for path in (Path(name + ".time"), Path(name + ".alloc"))
    }}
    for case in measure.CASES:
        n, _, _, calls, size, _ = measure.sample(name, "pbrs", case, "alloc", 0)
        low, high = [measure.sample(name, "pbrs", case, "ir", i)[-1] for i in (0, 1)]
        assert high > low
        result[case] = dict(ir=(high - low) / 500, calls=int(calls) / n, bytes=int(size) / n)
    with open(name + ".json", "x") as out:
        json.dump(result, out, indent=2)
        out.write("\n")


def select_run(name):
    if name == "long":
        measure.MODES = {"cpu": 16}
        measure.CASES = {k: 4 * v for k, v in measure.CASES.items()}


def reused_peer(path):
    """Price Prost's reusable buffer against the direct typed input on both links."""
    with gzip.open(path, "rt", newline="") as f:
        costs = {(r["variant"], r["peer"], r["case"], int(r["block"])):
                 [int(r[key]) / int(r["iters"]) for key in ("cpu_ns", "wall_ns")]
                 for r in csv.DictReader(f) if r["mode"] == "cpu"}
    for suffix in ("1", "6", "2", "0"):
        pairs = []
        for i in range(measure.MODES["cpu"]):
            direct = costs["new", "pbrs", "typed" + suffix, i]
            peers = [costs[v, "prost", "reuse" + suffix, i] for v in ("base", "new")]
            pairs.append([min(a, b) / x for (a, b), x in zip(zip(*peers), direct, strict=True)])
        cpu, wall = map(median, zip(*pairs))
        print(f"{path} Prost reuse / pbrs direct {suffix} CPU {cpu:.3f} wall {wall:.3f}")


def verify():
    snapshots = {b: load(b + ".json") for b in tails.BUILDS}
    hashes = {k: v for snap in snapshots.values() for k, v in snap["sha256"].items()}
    cpus = set()
    for name in ("paired", "long"):
        select_run(name)
        meta = load(name + ".json")
        latency = load(name + "-tails.json.gz")
        if (meta["sha256"] != hashes or latency["cpu"] != meta["cpu"]
                or any(latency["sha256"][b] != hashes[b + ".time"] for b in tails.BUILDS)):
            raise ValueError("inconsistent timing and snapshot captures")
        cpus.add(meta["cpu"])
        measure.report(Path(name + ".csv.gz"))
        reused_peer(name + ".csv.gz")
        tails.report(latency, tuple(measure.CASES))
    if len(cpus) != 2:
        raise ValueError("expected two CPUs")
    with gzip.open("paired.csv.gz", "rt", newline="") as f:
        rows = {(r["variant"], r["case"], r["mode"], r["block"]): r
                for r in csv.DictReader(f) if r["peer"] == "pbrs"}
    for case in measure.CASES:
        for variant, build in (("base", "base"), ("new", "trial")):
            low, high = (int(rows[variant, case, "ir", i]["ir"]) for i in ("0", "1"))
            alloc = rows[variant, case, "alloc", "0"]
            counts = {k: int(alloc[k]) / int(alloc["iters"]) for k in ("calls", "bytes")}
            if snapshots[build][case] != dict(ir=(high - low) / 500, **counts):
                raise ValueError(f"snapshot differs from paired capture for {build} {case}")
    summarize(["."])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", choices=["base", "trial", "paired", "long"])
    args = parser.parse_args()
    if args.capture in tails.BUILDS:
        snapshot(args.capture)
    elif args.capture:
        name = args.capture
        select_run(name)
        measure.capture(Path(name + ".csv"), "trial")
        sys.argv[1:] = [name + "-tails.json.gz", "--capture"]
        tails.main(tuple(measure.CASES), ".time")
    else:
        verify()
