"""Run pinned to a single CPU. Supply an empty output directory containing the four binaries."""
import csv
import hashlib
from pathlib import Path
import random
from statistics import median
import subprocess
import sys


CASES = ("unique", "borrowed", "shared", "spare", "slice")
SIZES = {8: 1024, 128: 1024, 65_536: 16}
BLOCKS = 12


def collect(out):
    rng = random.Random(51023)
    order = ["base", "current"]
    cases = [(kind, size) for kind in CASES for size in SIZES]

    def run(role, kind, size):
        result = subprocess.check_output([out / role, kind, str(size), str(SIZES[size])], text=True)
        return tuple(map(int, result.split()))

    with (out / "binaries.sha256").open("x") as hashes:
        for role in order:
            for suffix in ("", "-alloc"):
                path = out / (role + suffix)
                print(hashlib.sha256(path.read_bytes()).hexdigest(), path.name, sep="  ", file=hashes)
    with (out / "samples.csv").open("x") as target:
        writer = csv.writer(target, lineterminator="\n")
        writer.writerow(["case", "size", "batch", "block", "role", "cpu_ns", "p50_ns", "p99_ns",
                         "allocations", "requested_bytes"])
        counts = {(k, s, r): run(r + "-alloc", k, s) for k, s in cases for r in order}
        for block in range(BLOCKS):
            for kind, size in rng.sample(cases, len(cases)):
                for role in order:
                    writer.writerow([kind, size, SIZES[size], block, role, *run(role, kind, size),
                                     *counts[kind, size, role]])
            order.reverse()


def report(out):
    with (out / "samples.csv").open() as data:
        rows = list(csv.DictReader(data))
    assert len(rows) == BLOCKS * 2 * len(CASES) * len(SIZES)
    print("| Input | Bytes | Before ns | Trial ns | Paired speedup | Wins | Allocations | Requested bytes |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for kind in CASES:
        for size, n in SIZES.items():
            cpu = {"base": {}, "current": {}}
            counts = {}
            for r in rows:
                if r["case"] != kind or int(r["size"]) != size:
                    continue
                role, block = r["role"], int(r["block"])
                assert block in range(BLOCKS) and block not in cpu[role] and int(r["batch"]) == n
                assert 0 < int(r["p50_ns"]) <= int(r["p99_ns"]) and int(r["cpu_ns"]) > 0
                cpu[role][block] = int(r["cpu_ns"]) / (n * 256)
                charge = (int(r["allocations"]) / n, int(r["requested_bytes"]) / n)
                assert charge == counts.setdefault(role, charge)
            a, b = cpu.values()
            pairs = [a[i] / b[i] for i in range(BLOCKS)]
            delta = [f"{x:g} → {y:g}" for x, y in zip(counts["base"], counts["current"], strict=True)]
            print(f"| {kind} | {size:,} | {median(a.values()):,.1f} | {median(b.values()):,.1f} | "
                  f"{median(pairs):.3f}× | {sum(p > 1 for p in pairs)}/{BLOCKS} | {delta[0]} | {delta[1]} |")


if __name__ == "__main__":
    root = Path(sys.argv[1]).resolve()
    if "--capture" in sys.argv[2:]:
        collect(root)
    report(root)
