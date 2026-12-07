"""Verify the three saved samples and reproduce their shared 2x Prost results."""

import gzip
import hashlib
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "tonic-bench"))
from summary import OPERATIONS, read_report, sample_median


def main():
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

    for metric, operation in OPERATIONS.items():
        passing = [
            {name for name, row in run.items()
             if sample_median(row, f"prost_{metric}") / sample_median(row, f"pbrs_{metric}") >= 2}
            for run in runs
        ]
        shared = set.intersection(*passing)
        print(operation, [len(group) for group in passing], len(shared), ", ".join(sorted(shared)))

    for run in runs:
        row = run["rpc_sparse_path"]
        ours, prost, upb = (sample_median(row, f"{peer}_dec") for peer in ("pbrs", "prost", "v4"))
        print(f"/v1/items decode: {ours:.3f} / {prost:.3f} / {upb:.3f} ns; "
              f"{prost / ours:.3f}x Prost, {upb / ours:.3f}x Rust/upb")


if __name__ == "__main__":
    main()
