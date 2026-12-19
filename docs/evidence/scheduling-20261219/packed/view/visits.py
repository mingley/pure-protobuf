"""Parse once, traverse each generated field one, two or eight times, then drop."""
import csv
import hashlib
from itertools import permutations, product
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess
import sys

CASES = [f"{prefix}_{kind}_8" for prefix, kind in product(("packed", "shuffled"), ("int32", "uint32"))]
ROLES = ("before", "view", "prost")
ORDERS = list(permutations(ROLES))
VISITS = (1, 2, 8)


def collect(out):
    with (out / "visits.sha256").open("x") as hashes:
        for name in ("before-visits", "view-visits"):
            print(hashlib.sha256((out / name).read_bytes()).hexdigest(), name, sep="  ", file=hashes)
    with (out / "visits.csv").open("x", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(["case", "reads", "block", "role", "cpu_ns", "wall_ns", "iterations",
                         "checksum", "wire_fnv1a64", "wire_bytes", "input_count"])
        cases = list(product(CASES, VISITS))
        for block, order in enumerate(ORDERS):
            random.Random(715 + block).shuffle(cases)
            for case, n in cases:
                for role in order:
                    binary = out / ("before-visits" if role == "before" else "view-visits")
                    backend = "prost" if role == "prost" else "pbrs"
                    args = [binary, case, backend, "read_all", "150000", "1"]
                    result = json.loads(subprocess.check_output(args, env={**os.environ, "READS": str(n)}))
                    assert result["semantic_prechecks"] and not result["allocation_instrumentation"]
                    assert result["backend"] == backend and result["case"] == case and result["reads"] == n
                    sample, = result["samples"]
                    writer.writerow([case, n, block, role, sample["cpu_ns"], sample["wall_ns"],
                                     sample["iterations"], result["checksum"], result["wire_fnv1a64"],
                                     result["wire_bytes"], result["input_count"]])


def compare(out):
    cases = {}
    verify = {}
    for r in csv.DictReader((out / "visits.csv").open()):
        case, n, block, role = r["case"], int(r["reads"]), int(r["block"]), r["role"]
        assert case in CASES and n in VISITS and block in range(6)
        identity = tuple(r[k] for k in ("checksum", "wire_fnv1a64", "wire_bytes", "input_count"))
        assert identity == verify.setdefault(case, identity)
        group = cases.setdefault((case, n), {}).setdefault(block, {})
        assert role not in group and int(r["iterations"]) == 150000
        assert int(r["cpu_ns"]) > 0 and int(r["wall_ns"]) > 0
        group[role] = int(r["cpu_ns"]) / 150000
    print("| Input | Reads | Before ns | Trial ns | Prost ns | Before/trial | Wins | Prost/trial | Wins |")
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for case, n in product(CASES, VISITS):
        pairs = cases[case, n]
        for i, order in enumerate(ORDERS):
            assert tuple(pairs[i]) == order
        times = [f"{median(r[label] for r in pairs.values()):.1f}" for label in ROLES]
        for role in ("before", "prost"):
            ratios = [r[role] / r["view"] for r in pairs.values()]
            times.extend([f"{median(ratios):.3f}×", f"{sum(x > 1 for x in ratios)}/6"])
        print(f"| {case} | {n} | " + " | ".join(times) + " |")


if __name__ == "__main__":
    root = Path(sys.argv[1])
    if "--capture" in sys.argv[2:]:
        collect(root)
    compare(root)
