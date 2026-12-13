"""Measure generated reads and validate the paired samples before reporting."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import random
import re
from statistics import median
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "packed-construction-20261211"))
import measure

CASES = [f"readgroup{n}" for n in (1, 2, 4, 8, 16, 32, 64)]
CASES += ["readblend256", "readalternating256", "readrange256", "readnegative256", "readpairs256"]
PEERS = ("pbrs", "prost")
WINDOWS = {"cpu": 16, "tails": 8, "alloc": 2, "ir": 2}
SAMPLES = 1024


def capture(path, repeat):
    cpu = max(os.sched_getaffinity(0))
    os.sched_setaffinity(0, {cpu})
    measure.CASES = dict.fromkeys(CASES, 24000 if repeat else 6000)
    before = measure.cgroup()
    hashes = {b: hashlib.sha256(Path(b).read_bytes()).hexdigest()
              for b in ("base.time", "base.alloc")}
    rows = []
    for mode, blocks in WINDOWS.items():
        if repeat and mode in ("alloc", "ir"):
            continue
        print(f"CPU {cpu} {mode}", flush=True)
        for block in range(blocks):
            order = CASES.copy()
            random.Random(8261 + block // 2).shuffle(order)
            for i, case in enumerate(order):
                peers = PEERS if (i + block) % 2 else PEERS[::-1]
                if mode == "tails" and i == 0:
                    peers = (*peers, "clock")
                for peer in peers:
                    if mode == "tails":
                        op, n = re.fullmatch(r"([a-z]+)(\d+)", case).groups()
                        cmd = ["./base.time", peer, op, n, str(SAMPLES), "tails"]
                        row = list(map(int, subprocess.check_output(cmd, text=True).splitlines()))
                    else:
                        row = list(map(int, filter(lambda x: x != "",
                                   measure.sample("base", peer, case, mode, block))))
                    rows.append([mode, block, case, peer, row])
    delta = {k: v - before[k] for k, v in measure.cgroup().items()}
    data = dict(cpu=cpu, repeat=repeat, binaries=hashes, cgroup_delta=delta, rows=rows)
    with gzip.open(path, "xt", encoding="ascii") as stream:
        json.dump(data, stream, separators=(",", ":"))


def validate(path):
    with gzip.open(path, "rt", encoding="ascii") as stream:
        data = json.load(stream)
    repeat = data["repeat"]
    rows = {}
    for mode, block, case, peer, values in data["rows"]:
        key = (mode, block, "clock" if peer == "clock" else case, peer)
        if key in rows or case not in CASES or not all(type(x) is int and x > 0 for x in values):
            raise ValueError(f"duplicate or invalid sample {key}")
        if mode == "tails":
            if len(values) != SAMPLES:
                raise ValueError(f"incomplete latency sample {key}")
        else:
            n = {"cpu": 24000 if repeat else 6000, "alloc": 2000, "ir": 500 * (block + 1)}[mode]
            if len(values) != (2 if mode == "ir" else 3) or values[0] != n:
                raise ValueError(f"invalid work count {key}")
        rows[key] = values
    expected = {(m, b, c, p) for m, count in WINDOWS.items()
                if not repeat or m in ("cpu", "tails")
                for b in range(count) for c in CASES for p in PEERS}
    expected.update(("tails", b, "clock", "clock") for b in range(WINDOWS["tails"]))
    if rows.keys() != expected:
        raise ValueError(f"missing or extra samples {expected ^ rows.keys()}")
    return data, rows


def report(path):
    data, rows = validate(path)
    print(f"CPU {data['cpu']}, repeat={data['repeat']}, {len(rows)} samples")

    def latency(case, peer):
        times = sorted(ns for b in range(WINDOWS["tails"])
                       for ns in rows["tails", b, case, peer])
        return [times[(len(times) * pct - 1) // 100] for pct in (50, 99)]

    def timing(case, peer, field):
        windows = (rows["cpu", b, case, peer] for b in range(WINDOWS["cpu"]))
        return [row[field] / row[0] for row in windows]

    def work(case, peer):
        if data["repeat"]:
            return ()
        alloc = [rows["alloc", b, case, peer] for b in range(WINDOWS["alloc"])]
        (n, a), (m, b) = (rows["ir", i, case, peer] for i in (0, 1))
        if alloc[0] != alloc[1] or b <= a:
            raise ValueError(f"inconsistent counters for {case} {peer}")
        count, calls, size = alloc[0]
        return (calls / count, size / count, (b - a) / (m - n))

    print("Clock p50/p99 (ns)", *latency("clock", "clock"))
    print("Case, then pbrs/prost CPU ns, elapsed ns, paired CPU and elapsed ratios,"
          " pbrs p50 p99, prost p50 p99" +
          ("" if data["repeat"] else ", then calls, bytes, Ir for each peer"))
    for case in CASES:
        cpu, wall = ([timing(case, p, field) for p in PEERS] for field in (1, 2))
        paired = [median(b / a for a, b in zip(*times)) for times in (cpu, wall)]
        print(f"{case:20}", *(round(median(x), 1) for x in cpu + wall),
              *(round(r, 3) for r in paired), *latency(case, "pbrs"), *latency(case, "prost"),
              *work(case, "pbrs"), *work(case, "prost"))
    return data


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    parser.add_argument("--capture", action="store_true")
    parser.add_argument("--repeat", action="store_true")
    args = parser.parse_args()
    if args.capture:
        if args.path.exists():
            parser.error("use a fresh output path")
        capture(args.path, args.repeat)
    if report(args.path)["repeat"] != args.repeat:
        parser.error("use --repeat only for the long capture")
