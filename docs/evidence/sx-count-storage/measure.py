"""Reproduce PK-33j from a Linux checkout or replay the captured samples."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from itertools import permutations, product
import json
import os
from pathlib import Path
import random
import re
from statistics import median
import subprocess
import tempfile

FIXTURES = ("sx", "no-counts", "no-note", "no-name", "no-leaf", "only", "split")
WIDTHS = (0, 1, 2, 3, 8, 9, 16, 17, 24, 256)
CASES = FIXTURES + tuple(f"{pos}-{w}" for pos, w in product(("next", "last"), WIDTHS))
SOURCES = ("slice", "shared")
ROLES = ("base", "trial", "prost")
ORDERS = tuple(permutations(ROLES))


def operations(case):
    if case == "sx":
        return ("drop", "read", "first", "cached", "keep", "clone", "forward", "edit")
    if case in ("only", "split"):
        return ("drop", "read", "first", "cached", "forward")
    if case in ("next-16", "last-16"):
        return ("drop", "read", "clone", "forward", "edit")
    if case in FIXTURES:
        return ("drop", "read")
    return ("read",)


CELLS = [(case, f"{src}-{op}") for case, src in product(CASES, SOURCES)
         for op in operations(case)]
LIVE = list(product(CASES, SOURCES))


def samples(case):
    return 201 if case in FIXTURES and case != "sx" else 1001


def schedule():
    # Each cell sees every driver order exactly once. Shuffle cell order too.
    rng = random.Random(3310)
    orders = {c: rng.sample(ORDERS, len(ORDERS)) for c in CELLS}
    for rep in range(len(ORDERS)):
        for key in rng.sample(CELLS, len(CELLS)):
            yield rep, *key, orders[key][rep]


def invoke(root, role, binary, case, mode, n, *prefix):
    exe = root / ("base" if role == "prost" else role) / binary
    data = Path(os.environ["SX_GRPC_DIR"]) / "codec/data"
    cmd = [exe, data, case, mode, str(n), "prost" if role == "prost" else "pbrs"]
    if prefix:
        out = subprocess.check_output([*prefix, *cmd], text=True)
    else:
        cmd[0] = "counts-probe"
        out = subprocess.check_output(cmd, executable=exe, text=True)
    return list(map(int, out.split()))


def profile(root, role):
    def costs(key):
        c, m = key
        alloc = invoke(root, role, "count", c, m, 4)
        with tempfile.TemporaryDirectory(dir=root) as tmp:
            trace = Path(tmp) / f"{c}-{m}-{role}.cg"
            invoke(root, role, "time", c, m, 8, "valgrind", "--tool=callgrind",
                   "--quiet", "--collect-atstart=no", "--toggle-collect=*record_window",
                   "--compress-pos=no", "--compress-strings=no", "--separate-callers=32",
                   f"--callgrind-out-file={trace}")
            ir = int(re.search(r"^summary: (\d+)$", trace.read_text(), re.M)[1])
            if c == "sx" and m in ("slice-read", "shared-read"):
                trace.rename(root / trace.name)
        return [c, m, *alloc, ir]

    with (root / f"{role}.jsonl").open("x") as out:
        for c, s in LIVE:
            v = invoke(root, role, "count", c, s + "-live", 1)
            print(json.dumps([c, s, *v]), file=out)
        with ThreadPoolExecutor(2) as pool:
            for row in pool.map(costs, CELLS):
                print(json.dumps(row), file=out, flush=True)


def pair(root):
    if len(os.sched_getaffinity(0)) != 1:
        raise ValueError("pin to one CPU")
    for r in ROLES:
        if len((root / f"{r}.jsonl").read_text().splitlines()) != len(LIVE) + len(CELLS):
            raise ValueError("run profile for all roles before timing")
    with (root / "times.jsonl").open("x") as out:
        for rep, c, m, roles in schedule():
            v = {r: invoke(root, r, "time", c, m, samples(c)) for r in roles}
            print(json.dumps([rep, c, m, v]), file=out, flush=True)


def numbers(values, length):
    if len(values) != length or any(type(x) is not int or x < 0 for x in values):
        raise ValueError(values)
    return values


def profiles(root):
    data = {}
    for role in ROLES:
        lines = (root / f"{role}.jsonl").read_text().splitlines()
        for line, key in zip(lines, LIVE + CELLS, strict=True):
            case, mode, *v = json.loads(line)
            if (case, mode) != key:
                raise ValueError(line)
            a, b, n, d = numbers(v, 4)
            if mode in SOURCES:
                if not min(a, b, n) or d > b or (case == "sx" and a != 114754):
                    raise ValueError(line)
                row = v
            else:
                if n != 4 or a % n or b % n or not d:
                    raise ValueError(line)
                row = (a // n, b // n, d / 8)
            data.setdefault(key, {})[role] = row
    for key in LIVE:
        if len({x[0] for x in data[key].values()}) != 1:
            raise ValueError(key)
    return data


def timings(root):
    data = {k: [] for k in CELLS}
    lines = (root / "times.jsonl").read_text().splitlines()
    for line, key in zip(lines, schedule(), strict=True):
        rep, case, mode, v = json.loads(line)
        if (rep, case, mode, tuple(v)) != key:
            raise ValueError(line)
        batch = {}
        for role in ROLES:
            cpu, p50, p99, size, n = numbers(v[role], 5)
            if size != 1 or n != samples(case) or not cpu or not 0 < p50 <= p99:
                raise ValueError(line)
            batch[role] = (cpu / n, p50, p99)
        data[case, mode].append(batch)
    return data


def replay(root):
    rows = profiles(root)
    pairs = timings(root)
    print("case source bytes    base, trial, Prost: live after parse, read, first alone")
    for k in LIVE:
        print(*k, rows[k]["base"][0], end="  ")
        for row in rows[k].values():
            print(*row[1:], end="  ")
        print()
    print("case operation    base, trial, Prost: requests bytes Ir meanCPU p50 p99 (ns)")
    print("    then trial vs base: Ir change, CPU/p50/p99 wins of six, median paired changes")
    for k in CELLS:
        print(*k, end="  ")
        for role, (req, size, ir) in rows[k].items():
            stats = [median(p[role][j] for p in pairs[k]) for j in range(3)]
            print(req, size, round(ir, 3), *(round(x, 2) for x in stats), end="  ")
        ir_change = rows[k]["trial"][2] / rows[k]["base"][2] - 1
        changes = [[p["trial"][j] / p["base"][j] - 1 for p in pairs[k]] for j in range(3)]
        print(f"{ir_change:+.3%}", *(sum(v < 0 for v in a) for a in changes),
              *(f"{median(a):+.2%}" for a in changes))
    for keys, labels, start in ((LIVE, ("parsed", "read", "saved"), 1),
                                (CELLS, ("requests", "bytes", "instructions"), 0)):
        for i, name in enumerate(labels, start):
            gains, losses = 0, []
            for k in keys:
                a, b = (rows[k][r][i] for r in ("base", "trial"))
                if b < a:
                    gains += 1
                if b > a:
                    losses.append(((b/a - 1) if a else float("inf"), *k))
            print(name, "lower", gains, "higher", len(losses), "over +1%",
                  [(c, m, f"{r:+.3%}") for r, c, m in sorted(losses) if r > 0.01])


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("action", choices=("profile", "pair", "replay"), nargs="?", default="replay")
    p.add_argument("root", nargs="?", type=Path, default=Path(__file__).parent)
    p.add_argument("--role", choices=ROLES)
    args = p.parse_args()
    if args.action == "profile":
        if not args.role:
            p.error("profile requires --role")
        profile(args.root, args.role)
    else:
        {"pair": pair, "replay": replay}[args.action](args.root)
