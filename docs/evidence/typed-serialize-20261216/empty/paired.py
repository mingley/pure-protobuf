"""Compare generated encoders, crossing both build orders with both peer orders."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import random
import re
from runpy import run_path
from statistics import median

HERE = Path(__file__).resolve().parent
driver = run_path(str(HERE.parent / "compare.py"))
CASES, PEERS = driver["CASES"], driver["PEERS"]
ARMS = ("base", "candidate")


def order(index, block):
    arms = ARMS if (index + block) % 2 else ARMS[::-1]
    peers = PEERS if (index + block + block // 2) % 2 else PEERS[::-1]
    return arms, peers


def capture(mode, blocks):
    mask = os.sched_getaffinity(0)
    if len(mask) != 1 or (mode == "cpu" and (blocks < 4 or blocks % 4)):
        raise ValueError("pin one CPU and use complete four-block cycles")
    ext = ".alloc" if mode == "alloc" else ".time"
    binaries = {arm: hashlib.sha256(Path(arm + ext).read_bytes()).hexdigest() for arm in ARMS}
    initial = driver["stats"]()
    rows = []
    for block in range(blocks if mode == "cpu" else 1):
        batch = list(enumerate(CASES))
        random.Random(381 + block).shuffle(batch)
        for index, case in batch:
            arms, peers = order(index, block)
            values = {}
            for arm in arms:
                values[arm] = {}
                for peer in peers:
                    def read(n, rounds):
                        return driver["sample"](mode, arm, case, peer, n, rounds)

                    if mode == "cpu":
                        result = read(10000, CASES[case])
                    else:
                        result = [read(500 if mode == "ir" else 1000, 1), read(1000, 1)]
                    values[arm][peer] = result
            rows.append(dict(case=case, block=block, n=10000 * CASES[case] if mode == "cpu" else 1000,
                             values=values))
    delta = {k: v - initial[k] for k, v in driver["stats"]().items()}
    return dict(mode=mode, blocks=blocks if mode == "cpu" else 1, cpu=next(iter(mask)),
                binaries=binaries, cgroup_delta=delta, rows=rows)


def read_file(path):
    data = json.loads(path.read_text())
    blocks, mode = data["blocks"], data["mode"]
    if (set(data["binaries"]) != set(ARMS) or mode not in ("cpu", "ir", "alloc")
            or any(not re.fullmatch("[a-f0-9]{64}", h) for h in data["binaries"].values())
            or len(set(data["binaries"].values())) != 2
            or (blocks < 4 or blocks % 4 if mode == "cpu" else blocks != 1)
            or len(data["rows"]) != len(CASES) * blocks):
        raise ValueError("incomplete run")
    groups = {case: [] for case in CASES}
    for i, case in enumerate(CASES):
        rows = [row for row in data["rows"] if row["case"] == case]
        for block, row in zip(range(blocks), rows, strict=True):
            n, v = row["n"], row["values"]
            arms, peers = order(i, block)
            if (block != row["block"] or tuple(v) != arms
                    or n != (10000 * CASES[case] if mode == "cpu" else 1000)):
                raise ValueError("wrong block, build order or operation count")
            for readings in v.values():
                if tuple(readings) != peers:
                    raise ValueError("unbalanced peer order")
                for pair in readings.values():
                    if mode == "alloc":
                        if (len(pair) != 2 or pair[0] != pair[1] or len(pair[0]) != 2
                                or any(type(x) is not int or x < 0 or x % n for x in pair[0])):
                            raise ValueError("allocation counter mismatch")
                    elif len(pair) != 2 or any(type(x) is not int or x <= 0 for x in pair):
                        raise ValueError("invalid reading")
                    elif mode == "ir" and pair[1] <= pair[0]:
                        raise ValueError("non-increasing instruction count")
            groups[case].append(row)
    return data, groups


def measured(root=HERE, runs=(("cpu", 12), ("longer", 36)), metric=0):
    groups = {case: [] for case in CASES}
    pins = None
    for name, blocks in runs:
        data, cases = read_file(root / (name + ".json"))
        identity = data["binaries"], data["cpu"]
        if (data["mode"] != "cpu" or data["blocks"] != blocks
                or data["cgroup_delta"]["nr_throttled"] or pins and identity != pins):
            raise ValueError("unmatched or throttled timings")
        pins = identity
        for case, rows in cases.items():
            for row in rows:
                v, n = row["values"], row["n"]
                groups[case].append((v["base"]["pbrs"][metric] / n,
                                     v["candidate"]["pbrs"][metric] / n,
                                     v["candidate"]["prost"][metric] / n))
    return groups


def costs(root):
    ir, instructions = read_file(root / "ir.json")
    alloc, allocations = read_file(root / "alloc.json")
    if ir["mode"] != "ir" or alloc["mode"] != "alloc" or ir["binaries"] != json.loads(
            (root / "cpu.json").read_text())["binaries"]:
        raise ValueError("wrong counter series")
    print("case peer | instructions before, after | requests and bytes before, after")
    for name in CASES:
        for peer in PEERS:
            counts, requests = [], []
            for arm in ARMS:
                low, high = instructions[name][0]["values"][arm][peer]
                counts.append((high - low) / 500)
                a = allocations[name][0]["values"][arm][peer][0]
                requests.append([v // 1000 for v in a])
            print(name, peer, *counts, *requests)


def table(groups):
    print("| Operation | Before | After | Prost | Paired CPU change | Wins vs before | Prost / after |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    for name, group in groups.items():
        old, new, prost = map(median, zip(*group, strict=True))
        delta = median(b / a for a, b, _ in group) - 1
        ratio = median(c / b for _, b, c in group)
        wins = sum(b < a for a, b, _ in group)
        print(f"| {name} | {old:.2f} | {new:.2f} | {prost:.2f} | {delta:+.1%} "
              f"| {wins}/{len(group)} | {ratio:.3f}× |")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--capture", choices=["cpu", "ir", "alloc"])
    cli.add_argument("--blocks", type=int, default=12)
    cli.add_argument("--output", type=Path)
    cli.add_argument("--root", type=Path, default=HERE)
    control = cli.add_mutually_exclusive_group()
    control.add_argument("--slice", action="store_true")
    control.add_argument("--held", action="store_true")
    control.add_argument("--aligned", action="store_true")
    control.add_argument("--costs", action="store_true")
    control.add_argument("--minimum", action="store_true")
    args = cli.parse_args()
    if args.capture:
        if not __debug__ or not args.output:
            cli.error("run without -O and supply --output")
        with args.output.open("x") as f:
            json.dump(capture(args.capture, args.blocks), f, separators=(",", ":"))
            f.write("\n")
        read_file(args.output)
    elif args.minimum:
        test, series = read_file(args.root / "minimum.json")
        previous, _ = read_file(args.root / "ir.json")
        if test["mode"] != "ir" or test["binaries"]["base"] != previous["binaries"]["candidate"]:
            raise ValueError("minimum reservation needs the previous timing binary as baseline")
        for case, (row,) in series.items():
            counts = []
            for arm in ARMS:
                low, high = row["values"][arm]["pbrs"]
                counts.append((high - low) / 500)
            print(case, *counts)
    elif args.costs:
        costs(args.root)
    elif args.slice:
        table(measured(args.root, (("slice", 12), ("slice-repeat", 36))))
    elif args.held:
        table(measured(args.root, (("held-slice", 12),)))
    elif args.aligned:
        table(measured(args.root, (("aligned", 12),)))
    else:
        table(measured(args.root))
