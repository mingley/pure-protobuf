"""Verify the archived measurements and print CPU, allocation and paired results."""
import argparse
import csv
import gzip
from collections import defaultdict
from pathlib import Path
from statistics import median

BACKENDS = ("default", "boxed", "prost")


def report(path):
    observations = defaultdict(dict)
    allocations = defaultdict(set)
    wire_hashes = defaultdict(set)
    with gzip.open(path, "rt") as stream:
        for row in csv.DictReader(stream, delimiter="\t"):
            case, backend = row["case"], row["backend"]
            key = (case, backend)
            iterations = int(row["iterations"])
            wire_hashes[case].add(row["wire_fnv1a"])
            if row["capture"] == "allocations":
                allocations[key].add((int(row["allocation_calls"]) / iterations,
                                      int(row["requested_bytes"]) / iterations))
            else:
                block = (row["capture"], int(row["block"]))
                values = observations[key]
                if block in values:
                    raise ValueError(f"duplicate {key}, {block}")
                values[block] = int(row["cpu_ns"]) / iterations
    if len(wire_hashes) != 44 or any(len(hashes) != 1 for hashes in wire_hashes.values()):
        raise ValueError("mismatched wires or missing cases")
    print("case                              default     boxed     Prost     boxed Δ1/Δ2   allocations (calls/bytes): default boxed Prost")
    for case in wire_hashes:
        absolute = []
        counts = []
        arms = BACKENDS[:2] if case.startswith("forward-") else BACKENDS
        for backend in arms:
            values = observations[case, backend]
            allocation_pair = allocations[case, backend]
            if len(values) != 12 or len(allocation_pair) != 1:
                raise ValueError(f"{case}/{backend}: inconsistent normalized counts {allocation_pair} or missing timings")
            absolute.append(f"{median(values.values()):8.2f}")
            calls, requested = next(iter(allocation_pair))
            counts.append(f"{calls:g}/{requested:g}")
        if len(absolute) == 2:
            absolute.append("       —")
        paired = []
        baseline = observations[case, "default"]
        selected = observations[case, "boxed"]
        for capture in ("timing-1", "timing-2"):
            ratios = [selected[capture, i] / baseline[capture, i] for i in range(6)]
            paired.append(f"{100 * (median(ratios) - 1):+.1f}%")
        print(f"{case:<33} {' '.join(absolute)}  {' / '.join(paired):>17}   {' '.join(counts)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path)
    report(parser.parse_args().data)
