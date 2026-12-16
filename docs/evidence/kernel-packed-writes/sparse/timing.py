"""Measure the public generated writer on one quiet CPU. Launch order is part of each row."""
from collections import defaultdict
from itertools import permutations
import json
import os
from pathlib import Path
from random import Random
from statistics import median
from subprocess import check_output
import sys

HERE = Path(__file__).resolve().parent
PEERS = {"f2-256": 131072, "f3-256": 131072, "f6-256": 131072, "mixed-256": 32768}
BATCH = ("f2-1 f2-8 f2-256 f3-256 f4-32 f5-16 f6-1 f6-256 f16-8 f2048-8 "
         "empty scalar blob suffix suffix-wide varint negative-first long-pair small-long-pair mixed-1 mixed-256")
SCALARS = ("all", "alternate", "empty", "first", "last")
ROLES = ("base", "sham", "final")


def jobs(peers):
    # Same base binary runs twice. Every position and predecessor occurs equally often.
    if peers:
        rows = [(case, "cpu", n, order) for case, n in PEERS.items()
                for order in permutations((*ROLES, "upb"))]
    else:
        cases = BATCH.split() + ["scalar/" + f for f in SCALARS]
        rows = [(case, op, 16384, order) for case in cases for op in ("write", "size")
                for order in permutations(ROLES) for _ in range(2)]
    Random(20261216).shuffle(rows)
    return rows


def measure(root, peers):
    if len(os.sched_getaffinity(0)) != 1:
        raise ValueError("pin to one quiet CPU")
    for case, op, n, order in jobs(peers):
        folder = root / Path(case).parent
        src = folder / "data" / Path(case).name
        result = {}
        for role in order:
            arm = folder / ("base" if role == "sham" else role)
            if peers:
                binary = [root / "peer", root / "desc"] if role == "upb" else [arm / "pbrs"]
                ns, length = map(int, check_output([*binary, src, str(n)]).split())
                if ns <= 0 or length != n * src.stat().st_size:
                    raise ValueError((case, role, ns, length))
                result[role] = ns
            else:
                result[role] = list(map(int, check_output([arm / "time", src, op, str(n)]).split()))
        print(json.dumps([case, op, n, result], separators=(",", ":")), flush=True)


def read(path, peers):
    out = defaultdict(list)
    for raw, (case, op, n, order) in zip(path.read_text().splitlines(), jobs(peers), strict=True):
        label, mode, count, values = json.loads(raw)
        if (label, mode, count, tuple(values)) != (case, op, n, order):
            raise ValueError("changed schedule")
        for v in values.values():
            fields = [v] if peers else v
            if (len(fields) != (1 if peers else 3) or any(type(x) is not int or x <= 0 for x in fields)
                    or (not peers and fields[1] > fields[2])):
                raise ValueError((case, mode, fields))
        out[case, op].append(values)
    return out


def report(root):
    rates = read(root / "peers.jsonl", True)
    for case, n in PEERS.items():
        rows = rates[case, "cpu"]
        def ratio(a, b):
            return [r[a] / r[b] for r in rows]
        ratios = ratio("upb", "final")
        rng = Random(725)
        draws = sorted(median(rng.choices(ratios, k=len(rows))) for _ in range(10000))
        print(case, "ns", {k: round(median(r[k] for r in rows) / n, 2) for k in (*ROLES, "upb")})
        print("A/A A/B C/Rust", *(round(median(sample), 4) for sample in
                                  (ratio("base", "sham"), ratio("base", "final"), ratios)),
              "95% interval", round(draws[249], 4), round(draws[9749], 4),
              "wins", sum(r > 1 for r in ratios), "2x", sum(r >= 2 for r in ratios))

    print("Case, operation, median p50 and p99 ns for stock, stock again and trial")
    for (case, op), rows in sorted(read(root / "timing.jsonl", False).items()):
        print(case, op, *(median(r[k][i] for r in rows) for k in ROLES for i in (1, 2)))


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] in ("--peers", "--controls"):
        measure(Path(sys.argv[2]), sys.argv[1] == "--peers")
    else:
        report(Path(sys.argv[1]) if len(sys.argv) > 1 else HERE)
