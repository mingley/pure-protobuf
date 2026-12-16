"""Measure generated setters against Prost and the prior runtime in balanced blocks."""
import argparse
import gzip
import json
import os
from itertools import combinations
from pathlib import Path
import random
from runpy import run_path
from statistics import median
import subprocess

HERE = Path(__file__).resolve().parent
P = run_path(str(HERE / "counts.py"))
BLOCKS = 24
PEERS = ("pbrs", "prost")


def jobs():
    for block in range(BLOCKS):
        cases = list(P["CASES"])
        random.Random(10417 + block).shuffle(cases)
        for kind, n in cases:
            batch, rounds = (256, 12) if n == 4096 else (1024, 96)
            for arm in P["ARMS"][::1 if block % 2 == 0 else -1]:
                for peer in PEERS[::1 if block % 4 < 2 else -1]:
                    yield [block, kind, n, arm, peer, batch, rounds]


def capture(path):
    data = dict(time=P["hashes"]("time"), cpus=sorted(os.sched_getaffinity(0)), rows=[])
    for job in jobs():
        _, k, n, arm, peer, batch, rounds = job
        output = subprocess.check_output([f"./{arm}.time", peer, k, str(n), str(batch), str(rounds)], text=True)
        data["rows"].append([job, list(map(int, output.split()))])
    if data["time"] != P["hashes"]("time"):
        raise ValueError("binary changed")
    with path.open("xb") as f:
        f.write(gzip.compress(json.dumps(data, separators=(",", ":")).encode(), mtime=0))


def measured(path=HERE / "timing.json.gz", counts=HERE / "counts.json"):
    data = json.loads(gzip.decompress(path.read_bytes()))
    profiles = json.loads(counts.read_text())
    if data["time"] != profiles["time"] or len(set(data["time"].values())) != 2 or len(data["cpus"]) != 1:
        raise ValueError("binary or affinity")
    result = {}
    for row, (k, n) in zip(profiles["rows"], P["CASES"], strict=True):
        if row[:2] != [k, n]:
            raise ValueError("profile order")
        for arm in P["ARMS"]:
            fields, peer, (a, b) = row[2][arm]
            P["validate"](arm, k, n, fields, 512)
            if not 0 < a < b or peer != ([512, 512*n] if k == "borrowed" and n else [0, 0]):
                raise ValueError("counts")
        result[k, n] = []
    runs = {}
    for (actual, values), job in zip(data["rows"], jobs(), strict=True):
        block, k, n, arm, peer, batch, rounds = job
        cpu, wall, requests, size, reused = values
        if actual != job or any(type(x) is not int for x in values) or min(cpu, wall) <= 0 or requests or size:
            raise ValueError("timing")
        P["validate"](arm, k, n, [0, 0, reused], 0)
        runs[block, k, n, arm, peer] = cpu / (batch * rounds)
    for k, n in result:
        for b in range(BLOCKS):
            result[k, n].append(tuple(runs[b, k, n, arm, peer] for arm in P["ARMS"] for peer in PEERS))
    return result


def combined(folder=HERE):
    names = ("timing", "repeat", "rebuild", "rebuild-repeat")
    runs = [measured(folder / (name + ".json.gz"), folder / "counts.json") for name in names]
    if any(a == b for a, b in combinations(runs, 2)):
        raise ValueError("duplicate run")
    return {case: [row for run in runs for row in run[case]] for case in P["CASES"]}


def report(results):
    print("| Input | Bytes | Before | After | Prost | CPU change | Wins vs before | Prost / after |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for (k, n), rows in results.items():
        costs = [f"{median(col):.2f}" for col in zip(*rows)]
        diff = median(new / old for old, _, new, _ in rows) - 1
        ratio = median(peer / new for _, _, new, peer in rows)
        wins = sum(new < old for old, _, new, _ in rows)
        print(f"| {k} | {n} | {costs[0]} | {costs[2]} | {costs[3]} | {diff:+.1%} | "
              f"{wins}/{len(rows)} | {ratio:.3f}× |")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--capture", action="store_true")
    p.add_argument("--counts", type=Path, default=HERE / "counts.json")
    p.add_argument("path", type=Path, nargs="?")
    args = p.parse_args()
    if args.capture:
        if not args.path:
            p.error("provide a fresh output path")
        capture(args.path)
    report(measured(args.path, args.counts) if args.path else combined(args.counts.parent))
