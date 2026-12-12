"""Compare public repeated-field copies in the generated codec consumer."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
from statistics import median
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "repeated-extend-20261212"))
from probe import PEERS, ORDERS, run

CASES = [("copy", n) for n in (0, 1, 4, 16, 64, 256)] + [
    ("reuse", 64), ("roundtrip", 0), ("roundtrip", 64),
    ("tags", 0), ("tags", 16), ("tags", 64),
    ("parse", 64), ("read", 64), ("append", 64),
]


def iterations(op):
    return 50000 if op in ("roundtrip", "tags") else 100000


def capture(peers):
    core = max(os.sched_getaffinity(0))
    os.sched_setaffinity(0, {core})
    hashes = {name: sha256(Path(name).read_bytes()).hexdigest()
              for p in peers if p != "prost" for name in (p + ".cpu", p + ".alloc")}
    rows = {(op, n, p): dict(op=op, length=n, peer=p, cpu_wall=[], iters=iterations(op))
            for op, n in CASES for p in peers}
    for i, order in enumerate(ORDERS):
        for op, n in CASES[i:] + CASES[:i]:
            for p in order:
                if p in peers:
                    rows[op, n, p]["cpu_wall"].append(run(p, op, n, "cpu", iterations(op)))
    for (op, n, p), row in rows.items():
        row["calls_bytes"] = [run(p, op, n, "alloc", 1024) for _ in range(2)]
        row["ir"] = [run(p, op, n, "ir", count) for count in (1024, 2048)]
    return dict(cpu=core, binaries=hashes, rows=list(rows.values()))


def verify(data, peers):
    rows = data["rows"]
    if [(r["op"], r["length"], r["peer"]) for r in rows] != [
            (op, n, p) for op, n in CASES for p in peers]:
        raise ValueError("missing or reordered cases")
    results = {}
    for row in rows:
        op, length, peer = row["op"], row["length"], row["peer"]
        pairs = row["cpu_wall"]
        if row["iters"] != iterations(op) or len(pairs) != len(ORDERS) or any(
                min(cpu, wall) <= 0 for cpu, wall in pairs):
            raise ValueError("invalid paired timing")
        (calls, size), again = row["calls_bytes"]
        first, second = row["ir"]
        if (calls, size) != tuple(again) or min(calls, size) < 0 or size % 1024 or calls % 1024:
            raise ValueError("unstable allocation totals")
        if not 0 < first < second:
            raise ValueError("invalid instructions")
        results[op, length, peer] = (
            [cpu / row["iters"] for cpu, wall in pairs],
            (second - first) / 1024, calls // 1024, size // 1024)
    return results


def report(data, peers):
    rows = verify(data, peers)
    print("operation length peer | median CPU ns | Ir allocs bytes | CPU ratios (base / peer, Prost / peer)")
    for (op, n, p), (times, ir, calls, size) in rows.items():
        ratios = []
        for ref in ("base", "prost"):
            if ref in peers:
                r = [a / b for a, b in zip(rows[op, n, ref][0], times)]
                ratios.append(f"{min(r):.3f}–{max(r):.3f}")
        print(op, n, p, f"| {median(times):.2f} | {ir:.1f} {calls} {size} |", *ratios)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true")
    parser.add_argument("--base-only", action="store_true")
    args = parser.parse_args()
    name = "before.json" if args.base_only else "samples.json"
    peers = ("base",) if args.base_only else PEERS
    if args.run:
        result = capture(peers)
        verify(result, peers)
        with Path(name).open("x") as out:
            json.dump(result, out, separators=(",", ":"))
            out.write("\n")
    else:
        result = json.loads((HERE / name).read_text())
    report(result, peers)
