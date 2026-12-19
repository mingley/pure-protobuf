"""Generated uint32 reads by width and two independent round-trip controls."""
import csv
from itertools import permutations
import json
import os
from pathlib import Path
import random
from statistics import median
import subprocess
import sys

WIDTHS = ["one", "two", "three", "four", "five", "one-two", "one-five",
          "mixed", "mixed-one", "mixed-two", "mixed-five", "one-mixed", "five-mixed"]
CASES = [(w, "packed_uint32_256", "read_all") for w in WIDTHS] + [
    ("singleton", "packed_uint32_1", "read_all"),
    ("eight", "packed_uint32_8", "read_all"),
    ("shuffle8", "shuffled_uint32_8", "read_all"),
    ("shuffle16", "shuffled_uint32_16", "read_all"),
    ("shuffle256", "shuffled_uint32_256", "read_all"),
    ("packed-control", "packed_256", "read_all"),
    ("bool-parse", "packed_bool_256", "parse_owned"),
    ("eight-parse", "packed_uint32_8", "parse_owned"),
    ("wide-round", "packed_uint64_256", "round_trip"),
    ("shuffle-round", "shuffled_uint64_256", "round_trip"),
]
ARMS = ["before", "trial", "prost"]
ORDERS = list(permutations(ARMS))


def measure(folder):
    with (folder / "controls.csv").open("x", newline="") as out:
        writer = csv.writer(out, lineterminator="\n")
        writer.writerow(["input", "block", "arm", "iterations", "cpu_ns", "wall_ns",
                         "checksum", "wire_fnv1a64", "wire_bytes", "input_count"])
        for b in range(12):
            cases = CASES.copy()
            random.Random(9108 + b).shuffle(cases)
            for entry in cases:
                name, case, operation = entry
                for arm in ORDERS[(b + CASES.index(entry)) % len(ORDERS)]:
                    binary = "control-trial" if arm == "trial" else "control-before"
                    codec = "prost" if arm == "prost" else "pbrs"
                    n = 98_304 if not case.endswith("_256") or operation == "parse_owned" else 49_152
                    proc = subprocess.check_output(
                        [folder / binary, case, codec, operation, str(n), "2"],
                        env=dict(os.environ, PBRS_WIDTHS=name))
                    r = json.loads(proc)
                    assert r["semantic_prechecks"] and not r["allocation_instrumentation"]
                    assert (r["case"], r["backend"], r["operation"]) == (case, codec, operation)
                    assert len(r["samples"]) == 2 and all(s["iterations"] == n for s in r["samples"])
                    totals = [sum(s[key] for s in r["samples"]) for key in ("cpu_ns", "wall_ns")]
                    writer.writerow([name, b, arm, 2*n, *totals, r["checksum"],
                                     r["wire_fnv1a64"], r["wire_bytes"], r["input_count"]])
                out.flush()


def report(folder):
    data, identities, placements = {}, {}, {}
    with (folder / "controls.csv").open() as f:
        for r in csv.DictReader(f):
            name, b, arm = r["input"], int(r["block"]), r["arm"]
            k = name, b, arm
            assert k not in data and int(r["wall_ns"]) > 0
            data[k] = int(r["cpu_ns"]) / int(r["iterations"])
            assert data[k] > 0
            placements.setdefault((name, b), []).append(arm)
            identity = tuple(r[x] for x in ("iterations", "checksum", "wire_fnv1a64",
                                             "wire_bytes", "input_count"))
            assert identities.setdefault(name, identity) == identity
    assert len(data) == len(CASES) * 12 * 3
    assert len({identities[name][2] for name in WIDTHS}) == len(WIDTHS)
    print("| Input | Before ns | Trial ns | Prost ns | Before/trial | Wins | Prost/trial | Wins |")
    print("| --- |" + " ---: |"*7)
    for i, (name, _, _) in enumerate(CASES):
        assert all(tuple(placements[name, b]) == ORDERS[(b+i) % 6] for b in range(12))
        times = [[data[name, b, arm] for b in range(12)] for arm in ARMS]
        cols = [f"{median(t):,.1f}" for t in times]
        for base in (times[0], times[2]):
            ratios = [a / b for a, b in zip(base, times[1], strict=True)]
            cols.extend([f"{median(ratios):.3f}×", f"{sum(x > 1 for x in ratios)}/12"])
        print(f"| {name} | " + " | ".join(cols) + " |")


if __name__ == "__main__":
    path = Path(sys.argv[1])
    if "--measure" in sys.argv:
        measure(path)
    report(path)
