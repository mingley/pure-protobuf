"""Run from the build directory or replay samples.json with Python 3.10+."""
import argparse
import json
import os
from itertools import permutations
from pathlib import Path
from statistics import median
from subprocess import check_output

PEERS = ("base", "candidate", "prost")
CASES = [("append", n) for n in (0, 1, 4, 16, 64, 256)] + [
    ("filter", 64), ("roundtrip", 64), ("push", 1), ("set", 16), ("parse", 16), ("parse", 256),
]
ORDERS = list(permutations(PEERS))


def run(peer, op, size, mode, n):
    binary, backend = ("base", "prost") if peer == "prost" else (peer, "pbrs")
    args = [f"./{binary}.{'alloc' if mode == 'alloc' else 'cpu'}", backend, op, str(size), f"{n:06}"]
    if mode == "ir":
        trace = Path(f"{peer}.{op}.{size}.{n}.out")
        args = ["valgrind", "--tool=callgrind", "--quiet", "--compress-strings=no",
                f"--callgrind-out-file={trace}", *args]
    cpu, wall, calls, amount = check_output(args, text=True).strip().split(",")
    if mode == "ir":
        total, = [int(x.split()[1]) for x in trace.read_text().splitlines() if x.startswith("totals:")]
        return total
    if mode == "alloc":
        return [int(calls), int(amount)]
    return [int(cpu), int(wall)]


def record(peers):
    core = max(os.sched_getaffinity(0))
    os.sched_setaffinity(0, {core})
    cells = {}
    for op, length in CASES:
        n = 50000 if op == "roundtrip" else 100000
        for peer in peers:
            cells[op, length, peer] = dict(op=op, length=length, peer=peer, iters=n, cpu_wall=[])
    for i, order in enumerate(ORDERS):
        for op, length in CASES[i:] + CASES[:i]:
            for peer in order:
                if peer in peers:
                    row = cells[op, length, peer]
                    row["cpu_wall"].append(run(peer, op, length, "cpu", row["iters"]))
    for (op, length, peer), row in cells.items():
        row["calls_bytes"] = [run(peer, op, length, "alloc", 1024) for _ in range(2)]
        row["ir"] = [run(peer, op, length, "ir", n) for n in (1024, 2048)]
    return list(cells.values())


def report(rows):
    expected = [(op, n, p) for op, n in CASES for p in PEERS]
    if [(r["op"], r["length"], r["peer"]) for r in rows] != expected:
        raise ValueError("Case inventory changed")
    samples = {}
    metrics = {}
    print("operation peer | CPU ns | allocations bytes | instructions | base / peer CPU | Prost / peer CPU")
    for r in rows:
        op, size, peer = r["op"], r["length"], r["peer"]
        if r["iters"] != (50000 if op == "roundtrip" else 100000):
            raise ValueError("Iteration count changed")
        times = [cpu / r["iters"] for cpu, wall in r["cpu_wall"] if cpu > 0 and wall > 0]
        (calls, amount), repeat = r["calls_bytes"]
        ir1, ir2 = r["ir"]
        if len(times) != 6 or len(r["cpu_wall"]) != 6 or not 0 < ir1 < ir2:
            raise ValueError("Incomplete timing or instruction samples")
        if (calls, amount) != tuple(repeat) or min(calls, amount) < 0 or calls % 1024 or amount % 1024:
            raise ValueError("Unstable allocation count")
        samples[op, size, peer] = times
        metrics[op, size, peer] = calls // 1024, amount // 1024, (ir2 - ir1) / 1024
    for (op, size, peer), times in samples.items():
        calls, amount, ir = metrics[op, size, peer]
        ranges = []
        for control in ("base", "prost"):
            ratios = [b / t for b, t in zip(samples[op, size, control], times)]
            ranges.append(f"{min(ratios):.3f}–{max(ratios):.3f}")
        print(op, size, peer, f"| {median(times):.2f} | {calls} {amount} | {ir:.1f} |",
              " | ".join(ranges))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", action="store_true", help="capture fresh processes in the build directory")
    args = parser.parse_args()
    if args.run:
        data = record(PEERS)
        with Path("samples.json").open("x") as f:
            for_json = [json.dumps(r, separators=(",", ":")) for r in data]
            f.write("[\n" + ",\n".join(for_json) + "\n]\n")
    else:
        data = json.loads(Path(__file__).with_name("samples.json").read_text())
    report(data)
