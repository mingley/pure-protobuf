#!/usr/bin/env python3
"""Report every operation from the checked data, including comparators and negative controls."""
import argparse
import csv
import gzip
import statistics
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent
CAPTURES = ("separate-1", "separate-2", "ordered", "swapped")


def parse_args():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--experiment", choices=("final", "reuse", "transient", "rebuild"), default="final")
    parser.add_argument("--data", type=Path, default=ROOT / "observations.tsv.gz")
    return parser.parse_args()


def median(values):
    return statistics.median(values)


def main():
    args = parse_args()
    with gzip.open(args.data, "rt") as data:
        rows = [row for row in csv.DictReader(data, delimiter="\t")
                if row["experiment"] == args.experiment]
    signals = defaultdict(dict)
    identities = defaultdict(set)
    memory = {}
    for row in rows:
        case = row["case"]
        identities[case].add((row["wire_bytes"], row["wire_fnv1a"], row["checksum"]))
        backend = row["variant"], row["backend"]
        iters = int(row["iterations"])
        if row["capture"] == "allocations":
            memory[case, backend] = (int(row["allocation_calls"]) / iters, int(row["requested_bytes"]) / iters)
        else:
            key = case, row["capture"], backend
            block = int(row["block"])
            assert block not in signals[key]
            signals[key][block] = int(row["cpu_ns"]) / iters
    baseline = "base", "pbrs"
    candidate = "candidate", "pbrs"
    peer = "base", "prost"
    peer_other = "candidate", "prost"
    print("case\tbase/new/prost ns*\tnew/base CPU % (wins/8), by capture\tProst A/A CPU %\tbase/new/prost calls:bytes")
    for case, fingerprint in identities.items():
        assert len(fingerprint) == 1
        allocations = [memory[case, arm] for arm in (baseline, candidate, peer)]
        ticks = [median([sample for capture in CAPTURES[:2]
                         for sample in signals[case, capture, key].values()])
                 for key in (baseline, candidate, peer)]
        changes = []
        drifts = []
        for capture in CAPTURES:
            old = signals[case, capture, baseline]
            new = signals[case, capture, candidate]
            other = signals[case, capture, peer]
            other_new = signals[case, capture, peer_other]
            if not old:
                continue
            assert old.keys() == new.keys() == other.keys() == other_new.keys() == set(range(8))
            differences = [100 * (new[block] / old[block] - 1) for block in old]
            changes.append(f"{median(differences):+.1f}({sum(delta < 0 for delta in differences)})")
            drifts.append(f"{median([100 * (other_new[b] / other[b] - 1) for b in other]):+.1f}")
        print("\t".join((case, "/".join(f"{value:.1f}" for value in ticks), ", ".join(changes),
                         ", ".join(drifts), " ".join(f"{calls:g}:{size:g}" for calls, size in allocations))))
    print("* Pooled independently linked median process CPU ns/op. Captures: separate-1, separate-2, ordered, swapped.")


if __name__ == "__main__":
    main()
