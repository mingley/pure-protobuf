"""Verify three saved codec surveys and find the cases meeting a Prost speed target in all three."""

import argparse
import gzip
import hashlib
import json
import math
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "tonic-bench"))
from summary import OPERATIONS, read_report, sample_median


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--prost-target", type=float, metavar="FACTOR",
        help="score this Prost/pbrs time ratio and print totals (default: original 2× report)",
    )
    args = parser.parse_args()
    target = 2.0 if args.prost_target is None else args.prost_target
    if not math.isfinite(target) or target < 1:
        parser.error("--prost-target must be finite and at least 1")

    record = json.loads((HERE / "build-and-runs.json").read_text())
    runs = []
    for process in record["processes"]:
        path = HERE / f"raw-{process['repeat']}.json.gz"
        data = gzip.decompress(path.read_bytes())
        if hashlib.sha256(data).hexdigest() != process["raw_sha256"]:
            raise ValueError(f"{path.name}: raw SHA-256 mismatch")
        report = read_report(data.decode())
        fixtures = {row["name"]: row for row in report["rows"] if not row["detail"]}
        if len(fixtures) != 28 or sum(row["holdout"] for row in fixtures.values()) != 4:
            raise ValueError(f"{path.name}: unexpected fixture count")
        runs.append(fixtures)
    if len(runs) != 3 or any(run.keys() != runs[0].keys() for run in runs):
        raise ValueError("the three processes must contain the same fixtures")

    met_target = 0
    slower = 0
    for metric, operation in OPERATIONS.items():
        counts = [0] * len(runs)
        shared = []
        for name in sorted(runs[0]):
            ratios = [
                sample_median(run[name], f"prost_{metric}") / sample_median(run[name], f"pbrs_{metric}")
                for run in runs
            ]
            for index, ratio in enumerate(ratios):
                if ratio >= target:
                    counts[index] += 1
            if min(ratios) >= target:
                shared.append(name)
            if max(ratios) < 1:
                slower += 1
        print(operation, counts, len(shared), ", ".join(shared))
        met_target += len(shared)

    if args.prost_target is not None:
        total = len(runs[0]) * len(OPERATIONS)
        print(f"At least {target:g}× Prost in all three processes: {met_target}/{total}")
        print(f"Slower than Prost in all three processes: {slower}/{total}")

    for run in runs:
        row = run["rpc_sparse_path"]
        ours, prost, upb = (sample_median(row, f"{peer}_dec") for peer in ("pbrs", "prost", "v4"))
        print(f"/v1/items decode: {ours:.3f} / {prost:.3f} / {upb:.3f} ns; "
              f"{prost / ours:.3f}x Prost, {upb / ours:.3f}x Rust/upb")


if __name__ == "__main__":
    main()
