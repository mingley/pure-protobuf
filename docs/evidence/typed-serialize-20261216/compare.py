"""Read the recorded pairs or capture a single requested probe."""
import argparse
import hashlib
import itertools
import json
import os
from pathlib import Path
import random
import re
from statistics import median
import subprocess

# Each first-write batch contains 10,000 fresh values, outside the clock.
# Keep 1-byte, 10-byte, short ASCII and out-of-line strings as controls.
CASES = {
    "first.empty": 96, "first.id0": 56, "first.name0": 32,
    "first.id7": 14, "first.idwide": 12, "first.ada": 12, "first.name80": 8,
    "cached.empty": 128, "cached.id7": 14, "cached.ada": 12, "cached.name80": 12,
    "build.empty": 160, "build.id7": 160, "build.ada": 18,
}
ARMS = ("base", "preflight", "candidate")
ORDERS = tuple(itertools.permutations(ARMS))
PEERS = ("pbrs", "prost")
FOCUS = ("first.empty", "first.id0", "first.name0", "first.id7", "first.ada")


def sample(mode, arm, case, peer, n, rounds):
    fixture = "./" + arm + (".alloc" if mode == "alloc" else ".time")
    cmd = [fixture, peer, *case.split("."), str(n), str(rounds)]
    if mode == "ir":
        cmd = ["valgrind", "--quiet", "--tool=callgrind", "--collect-atstart=no",
               "--toggle-collect=output_window", "--callgrind-out-file=last.cg", *cmd]
    a, b = map(int, subprocess.check_output(cmd, text=True).strip().split(","))
    if mode != "ir":
        return [a, b]
    text = Path("last.cg").read_text()
    instructions = int(re.search(r"^totals: (\d+)$", text, re.M)[1])
    assert instructions > 0 and "output_window" in text and f"summary: {instructions}\n" in text
    return instructions


def stats():
    path = Path("/sys/fs/cgroup/cpu.stat")
    if not path.exists():
        return {}
    return {k: int(v) for k, v in map(str.split, path.read_text().splitlines())}


def capture(mode, cases, blocks):
    assert len(os.sched_getaffinity(0)) == 1
    ext = ".alloc" if mode == "alloc" else ".time"
    binaries = {arm: hashlib.sha256(Path(arm + ext).read_bytes()).hexdigest() for arm in ARMS}
    rows = []
    start = stats()
    if mode == "cpu":
        assert blocks >= 6 and blocks % 6 == 0
        for block in range(blocks):
            order = list(enumerate(cases))
            random.Random(381 + block).shuffle(order)
            for index, case in order:
                data = {}
                for j, arm in enumerate(ORDERS[(index + block) % 6]):
                    peers = PEERS if (block + index + j) % 2 else PEERS[::-1]
                    data[arm] = {p: sample(mode, arm, case, p, 10000, CASES[case]) for p in peers}
                rows.append(dict(case=case, block=block, n=10000 * CASES[case], values=data))
    else:
        for case in cases:
            # The reference is in the same binary as each trial, so record
            # its linked instruction count alongside the primary measurement.
            data = {}
            for arm in ARMS:
                data[arm] = {}
                for peer in PEERS:
                    counts = (500, 1000) if mode == "ir" else (1000, 1000)
                    data[arm][peer] = [sample(mode, arm, case, peer, n, 1) for n in counts]
            rows.append(dict(case=case, values=data))
            print(case, data, flush=True)
    delta = {k: v - start[k] for k, v in stats().items()}
    return dict(cpu=next(iter(os.sched_getaffinity(0))), mode=mode, blocks=blocks,
                cases=list(cases), binaries=binaries, cgroup_delta=delta, rows=rows)


def report(d):
    mode, blocks, cases = d["mode"], d["blocks"], d["cases"]
    assert tuple(cases) in (FOCUS, tuple(CASES))
    assert set(d["binaries"]) == set(ARMS)
    assert len(d["rows"]) == len(cases) * (blocks if mode == "cpu" else 1)
    print(mode, "core", d["cpu"], "throttles", d["cgroup_delta"].get("nr_throttled"))
    if mode == "cpu":
        print("case CPU ns base / preflight / candidate / Prost. CPU and wall change vs base.")
    for index, case in enumerate(cases):
        rows = [row for row in d["rows"] if row["case"] == case]
        if mode != "cpu":
            assert len(rows) == 1
            data = rows[0]["values"]
            for peer in PEERS:
                cells = []
                for arm in ARMS:
                    a, b = data[arm][peer]
                    if mode == "ir":
                        assert b > a > 0
                        cells.append((b-a)/500)
                    else:
                        assert a == b and all(v >= 0 and v % 1000 == 0 for v in a)
                        cells.append([v//1000 for v in a])
                print(case, peer, *cells)
            continue
        assert [r["block"] for r in rows] == list(range(blocks))
        for r in rows:
            assert r["n"] == 10000 * CASES[case]
            assert tuple(r["values"]) == ORDERS[(index + r["block"]) % 6]
            for by_peer in r["values"].values():
                assert set(by_peer) == set(PEERS) and all(len(v) == 2 and min(v) > 0 for v in by_peer.values())

        def values(arm, metric=0, peer="pbrs"):
            return [r["values"][arm][peer][metric] / r["n"] for r in rows]

        a, b, c = [values(arm) for arm in ARMS]
        p = values("candidate", peer="prost")
        deltas = []
        for metric in range(2):
            for arm in ARMS[1:]:
                ratios = [x/y for x, y in zip(values(arm, metric), values("base", metric))]
                deltas.append(f"{median(ratios)-1:+.2%} ({sum(x < 1 for x in ratios)}/{blocks})")
        print(f"{case:15}", *(f"{median(v):.2f}" for v in [a,b,c,p]), *deltas,
              f"Prost/candidate {median(x/y for x, y in zip(p,c)):.3f}x")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Use python3 without -O")
    cli = argparse.ArgumentParser()
    cli.add_argument("path", type=Path)
    cli.add_argument("--capture", choices=["ir", "alloc", "cpu"])
    cli.add_argument("--blocks", type=int, default=12)
    cli.add_argument("--focus", action="store_true")
    args = cli.parse_args()
    if args.capture:
        with args.path.open("x") as f:
            result = capture(args.capture, FOCUS if args.focus else CASES, args.blocks)
            json.dump(result, f, separators=(",", ":"))
            f.write("\n")
    report(json.loads(args.path.read_text()))
