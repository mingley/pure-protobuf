"""Compare two versions of pbrs on matched edits that preserve unknown fields."""
import argparse
from hashlib import sha256
import json
import os
from pathlib import Path
import re
from statistics import median
from subprocess import check_output
from tempfile import TemporaryDirectory

BUILDS = ("base", "candidate")
LENGTHS = {"none": 4, "one": 7, "many": 100, "groups": 36}
CASES = [(op, s) for op in ("size", "owned", "reused") for s in LENGTHS]
COUNT = 200_000


def hashes():
    return {f"{p}/{m}": sha256((Path(p) / m).read_bytes()).hexdigest()
            for p in BUILDS for m in ("cpu", "alloc")}


def orders(cpus):
    if len(cpus) != 3:
        raise ValueError("expected three CPUs")
    for cpu in cpus:
        for i in range(4):
            for op, shape in CASES[i:] + CASES[:i]:
                yield cpu, op, shape, BUILDS if i % 2 == 0 else BUILDS[::-1]


def cost(p, op, shape, trace):
    totals = []
    for n in (1024, 2048):
        check_output(["valgrind", "--quiet", "--tool=callgrind", f"--callgrind-out-file={trace}",
                      f"./{p}/cpu", op, shape, str(n)])
        total, = [int(line.split()[1]) for line in trace.read_text().splitlines()
                  if line.startswith("totals:")]
        totals.append(total)
    alloc = [check_output([f"./{p}/alloc", op, shape, "1024"], text=True)
             for _ in range(2)]
    return [totals, [list(map(int, row.strip().split(",")[2:])) for row in alloc]]


def capture():
    cpus = sorted(os.sched_getaffinity(0))[-3:]
    start = hashes()
    times = []
    for cpu, op, shape, order in orders(cpus):
        os.sched_setaffinity(0, {cpu})
        results = {}
        for p in order:
            data = check_output([f"./{p}/cpu", op, shape, str(COUNT)], text=True)
            results[p] = list(map(int, data.split(",")[:2]))
        times.append([cpu, op, shape, results])
    with TemporaryDirectory() as directory:
        trace = Path(directory) / "profile"
        costs = [[op, s, {p: cost(p, op, s, trace) for p in BUILDS}] for op, s in CASES]
    if hashes() != start:
        raise ValueError("binary changed")
    return dict(binaries=start, times=times, costs=costs)


def report(data):
    if set(data["binaries"]) != {f"{p}/{m}" for p in BUILDS for m in ("cpu", "alloc")}:
        raise ValueError("missing binary")
    if any(not re.fullmatch("[0-9a-f]{64}", h) for h in data["binaries"].values()):
        raise ValueError("invalid fingerprint")
    times = data["times"]
    cpus = sorted({r[0] for r in times})
    for row, (cpu, op, s, order) in zip(times, orders(cpus), strict=True):
        if row[:3] != [cpu, op, s] or tuple(row[3]) != order:
            raise ValueError("unexpected case order")
        if any(len(pair) != 2 or min(pair) <= 0 for pair in row[3].values()):
            raise ValueError("invalid timing")
    print("Operation, unknowns, CPU ns, wall ns, CPU wins, Ir, calls, bytes")
    for (op, s, costs), case in zip(data["costs"], CASES, strict=True):
        if (op, s) != case or tuple(costs) != BUILDS:
            raise ValueError("reordered costs")
        calls, amount = (1, LENGTHS[s]) if op == "owned" else (0, 0)
        ir = []
        for (lo, hi), alloc in costs.values():
            if not 0 < lo < hi or alloc != [[1024 * calls, 1024 * amount]] * 2:
                raise ValueError("invalid cost or unexpected allocation")
            ir.append((hi - lo) / 1024)
        pairs = [r for _, name, key, r in times if (name, key) == case]
        ns = [median(t[p][i] / COUNT for t in pairs) for i in (0, 1) for p in BUILDS]
        print(op, s, *(f"{v:.2f}" for v in ns),
              sum(t["base"][0] > t["candidate"][0] for t in pairs),
              *(f"{v:.2f}" for v in ir), calls, amount)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--run", action="store_true")
    source.add_argument("--data-dir", type=Path, default=Path(__file__).resolve().parent,
                        help="directory of saved JSON files to replay")
    args = parser.parse_args()
    if args.run:
        with Path("unknown.json").open("x") as out:
            data = capture()
            json.dump(data, out, separators=(",", ":"))
            out.write("\n")
    else:
        data = json.loads((args.data_dir / "unknown.json").read_text())
    report(data)
