"""Replay or collect first-access costs through the generated SX consumer."""
import argparse
from itertools import product
import json
from pathlib import Path
import re
from statistics import median
import sys

sys.path.insert(0, str(Path("docs/evidence/sx-count-storage").resolve()))
import measure as m

SHAPES = ("sx", "only", "split", "next-0") + tuple(
    f"{kind}-{n}" for kind, n in product(("small", "mixed"), range(4, 10)))
PARTS = ("cold", "warm", "fresh", "reserved")


def ops(case):
    if case in ("sx", "only", "split"):
        return m.operations(case)
    return ("first", "read", "edit") if case in ("mixed-4", "mixed-5", "small-8") else ("first", "read")


m.LIVE = list(product(SHAPES, m.SOURCES))
m.CELLS = [(c, f"{s}-{op}") for c, s in m.LIVE for op in ops(c)]
m.samples = lambda c: 1001 if c not in ("only", "split") else 401


def profile(root, role):
    m.profile(root, role)
    if role == "prost":
        return
    costs = {}
    for mode in PARTS + ("slice-first", "shared-first"):
        name = "parts" if mode in PARTS else "sx"
        alloc = m.invoke(root, role, "count", name, mode, 4)
        trace = root / f"{mode}-{role}.cg"
        m.invoke(root, role, "time", name, mode, 8, "valgrind", "--tool=callgrind",
                 "--quiet", "--collect-atstart=no", "--toggle-collect=*record_window",
                 "--compress-pos=no", "--compress-strings=no", "--separate-callers=32",
                 f"--callgrind-out-file={trace}")
        ir = int(re.search(r"^summary: (\d+)$", trace.read_text(), re.M)[1])
        costs[mode] = [*alloc, ir]
    with (root / f"{role}-parts.json").open("x") as out:
        print(json.dumps(costs), file=out)


def hist(root, role, rows):
    source = (root / role / "hist.txt").read_text().splitlines()
    parsed = {}
    for line in source:
        name, *rest = line.split()
        length, width, calls, requested, live, count = m.numbers(list(map(int, rest)), 6)
        key = (name, length, width)
        if key in parsed or name not in m.SOURCES or not 4 <= length <= 8:
            raise ValueError(line)
        if not length <= width <= 2*length or not calls or not count or not 0 < live <= requested:
            raise ValueError(line)
        parsed[key] = (calls, requested, live, count)
    for source in m.SOURCES:
        data = [v for k, v in parsed.items() if k[0] == source]
        if sum(v[3] for v in data) != 1000:
            raise ValueError(source)
        totals = tuple(sum(v[j]*v[3] for v in data) for j in range(3))
        check = rows["sx", source + "-first"][role][:2]
        _, before, after, _ = rows["sx", source][role]
        if totals != (*check, after - before):
            raise ValueError((source, totals))
        print(role, source, "first read requests, requested and retained bytes", *totals)
    return {k: v[-1] for k, v in parsed.items()}


def components(root, rows):
    if hist(root, "base", rows) != hist(root, "trial", rows):
        raise ValueError("fixture distributions differ")
    runs = {p: {r: [] for r in ("base", "trial")} for p in PARTS}
    lines = (root / "parts.jsonl").read_text().splitlines()
    for line, (i, p, roles) in zip(lines, orders(), strict=True):
        rep, key, values = json.loads(line)
        if rep != i or key != p or tuple(values) != roles:
            raise ValueError(line)
        for role, result in values.items():
            cpu, p50, p99, batch, n = m.numbers(result, 5)
            if batch != 1 or n != 1001 or not cpu or not 0 < p50 <= p99:
                raise ValueError(line)
            runs[p][role].append((cpu/n, p50, p99))
    print("stage requests bytes Ir meanCPU p50 p99 (ns)")
    for role in ("base", "trial"):
        costs = json.loads((root / f"{role}-parts.json").read_text())
        if tuple(costs) != PARTS + ("slice-first", "shared-first"):
            raise ValueError(role)
        for op, stats in costs.items():
            a, b, n, ir = m.numbers(stats, 4)
            if n != 4 or a % n or b % n or not ir:
                raise ValueError(stats)
            if op not in PARTS:
                if (a//n, b//n) != rows["sx", op][role][:2]:
                    raise ValueError(op)
                continue
            print(role, op, a//n, b//n, ir/8,
                  *(round(median(v[j] for v in runs[op][role]), 2) for j in range(3)))


def orders():
    for i in range(8):
        for j in range(4):
            k = (j+i) % 4
            roles = ("base", "trial") if (i+k) % 2 else ("trial", "base")
            yield i, PARTS[k], roles


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("mode", nargs="?", choices=("profile", "pair", "replay"), default="replay")
    cli.add_argument("directory", nargs="?", type=Path, default=Path(__file__).parent)
    cli.add_argument("--role", choices=m.ROLES)
    args = cli.parse_args()
    root = args.directory
    if args.mode == "profile":
        if not args.role:
            cli.error("profile requires --role")
        profile(root, args.role)
    elif args.mode == "pair":
        m.pair(root)
        with (root / "parts.jsonl").open("x") as out:
            for i, key, roles in orders():
                v = {role: m.invoke(root, role, "time", "parts", key, 1001) for role in roles}
                print(json.dumps([i, key, v]), file=out, flush=True)
    else:
        m.replay(root)
        components(root, m.profiles(root))


if __name__ == "__main__":
    main()
