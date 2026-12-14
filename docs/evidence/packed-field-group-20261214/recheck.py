"""Repeat paired pbrs timings with both the original and a separately linked consumer."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import random

from collect import BASE, CASES, args, output, throttled
from report import HERE, load, ratio

CASES_TO_RUN = ("shareread1", "sharereadedit1", "shareedgeparse1",
                "shareoverparse1", "shareoverparse2", "shareoverread1", "shareoverread2",
                "sharelargeparse1", "sharelargeparse2", "shareread2", "read1",
                "sharefullforward16", "fullforward16")
KEYS = [c + "/pbrs/rpc" for c in CASES_TO_RUN] + ["sharereadedit1/pbrs/ids"]
BINS = {"old": "./old/field.time", "new": "./field.time",
        "old2": "./old.mirror", "new2": "./new.mirror"}
ROUNDS = 20


def capture(cpu):
    os.sched_setaffinity(0, {cpu})
    before = throttled()
    rows = {name + "/" + k: [] for name in BINS for k in KEYS}
    for i in range(ROUNDS):
        rng = random.Random(5644 + i//2)
        for k in rng.sample(KEYS, len(KEYS)):
            names = rng.sample(list(BINS), len(BINS))
            n = CASES[k.split("/")[0]] * 4
            for b in names[::1 if i % 2 else -1]:
                u, v, x, y = output([BINS[b], *args(k), str(n)]).split(",")
                if x or y:
                    raise ValueError("unexpected counters")
                rows[b + "/" + k].append([n, int(u), int(v)])
    return dict(cpu=cpu, rows=rows, throttled=None if before is None else throttled()-before)


def replay(data, folder):
    hashes = data["sha256"]
    if len(set(hashes.values())) != 4:
        raise ValueError("need four distinct executables")
    for name in ("old", "new"):
        work = folder / name / "work.json.gz"
        if name == "new" and not work.exists():
            work = folder / "work.json.gz"
        if hashes[name] != load(work)["sha256"]["field.time"]:
            raise ValueError("wrong original build")
    if len(data["runs"]) != 2 or len({run["cpu"] for run in data["runs"]}) != 2:
        raise ValueError("need two CPUs")
    for run in data["runs"]:
        rows = run["rows"]
        print(f"CPU {run['cpu']}   throttle events {run['throttled']}")
        print("case/peer/shape               old/new CPU   elapsed   relink CPU  elapsed")
        if rows.keys() != {b + "/" + k for b in BINS for k in KEYS}:
            raise ValueError("missing case")
        for k in KEYS:
            for b in BINS:
                pairs = rows[b + "/" + k]
                if len(pairs) != ROUNDS or any(n != CASES[k.split('/')[0]]*4 or min(u, v) <= 0
                                               for n, u, v in pairs):
                    raise ValueError(k)
            ratios = [ratio(rows, "old"+suffix+"/"+k, "new"+suffix+"/"+k, clock)
                      for suffix in ("", "2") for clock in (1, 2)]
            print(f"{k:30}", *(f"{v:10.4f}" for v in ratios))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cpus", type=int, nargs=2, help="capture in the build directory")
    options = parser.parse_args()
    if options.cpus:
        if len(set(options.cpus)) != 2 or not set(options.cpus) <= os.sched_getaffinity(0):
            parser.error("choose two different available CPUs")
        hashes = {k: hashlib.sha256(Path(v).read_bytes()).hexdigest() for k, v in BINS.items()}
        data = dict(base=BASE, sha256=hashes, runs=[capture(cpu) for cpu in options.cpus])
        replay(data, Path("."))
        with gzip.open("recheck.json.gz", "xt") as f:
            json.dump(data, f, separators=(",", ":"))
    else:
        replay(load(HERE / "recheck.json.gz"), HERE)


if __name__ == "__main__":
    main()
