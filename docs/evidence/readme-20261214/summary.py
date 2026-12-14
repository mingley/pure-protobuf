"""Show the two comparisons using only Python and the saved samples."""
import argparse
import gzip
import hashlib
import json
from pathlib import Path
import runpy
import subprocess
import sys
from statistics import median

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("directory", nargs="?", default=Path(__file__).parent, type=Path)
parser.add_argument("--codec-only", action="store_true", help="skip the gRPC comparison")
args = parser.parse_args()
folder = args.directory
codec = runpy.run_path("tonic-bench/summary.py")
record = json.loads((folder / "build-and-runs.json").read_text())
print("Protobuf source", record["commit"])


def parse_runs():
    if [p["repeat"] for p in record["processes"]] != [1, 2, 3]:
        raise ValueError("expected three codec processes")
    runs = []
    for process in record["processes"]:
        raw = gzip.decompress((folder / f"raw-{process['repeat']}.json.gz").read_bytes())
        if hashlib.sha256(raw).hexdigest() != process["raw_sha256"]:
            raise ValueError("codec sample hash mismatch")
        report = codec["read_report"](raw.decode())
        if report["allocation_counts"] or report["pbrs_prost_encode_output"] != "owned":
            raise ValueError("unexpected allocation tracking or output mode")
        rows = [row for row in report["rows"] if not row["detail"]]
        by_name = {row["name"]: row for row in rows}
        if len(rows) != 28 or len(by_name) != 28 or (runs and by_name.keys() != runs[0].keys()):
            raise ValueError("unexpected codec fixtures")
        runs.append(by_name)
    return runs


runs = parse_runs()
totals = [0, 0, 0]
for metric, title in codec["OPERATIONS"].items():
    print(f"\n{title} | median ns (pbrs, Prost) | range of Prost / pbrs")
    counts = [0, 0, 0]
    for name in runs[0]:
        ours, peer = [[codec["sample_median"](run[name], f"{impl}_{metric}") for run in runs]
                      for impl in ("pbrs", "prost")]
        ratios = [p / o for p, o in zip(peer, ours)]
        print(f"{name:24s} {median(ours):10.2f} {median(peer):10.2f}   {min(ratios):.3f}–{max(ratios):.3f}")
        for i, won in enumerate((min(ratios) > 1, max(ratios) < 1, min(ratios) >= 3)):
            counts[i] += won
            totals[i] += won
    print(title, "pbrs faster, Prost faster, pbrs at 3x", *counts)
print("All 140 comparisons, pbrs faster, Prost faster, pbrs at 3x", *totals)

if not args.codec_only:
    rpc = Path(__file__).resolve().parent.parent / "grpc-endpoints-20261214"
    timing = json.loads((rpc / "plaintext" / "timing.json").read_text())
    print("\ngRPC source", timing["source"]["commit"], flush=True)
    subprocess.run([sys.executable, "-B", rpc / "report.py"], check=True)
