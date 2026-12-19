#!/usr/bin/env python3
"""Verify allocation deltas and wire identities for the packed and shuffled fixtures."""
import argparse
import csv
import json
from pathlib import Path
import runpy
import subprocess

args = argparse.ArgumentParser()
args.add_argument("before", type=Path)
args.add_argument("candidate", type=Path)
args.add_argument("--out", type=Path, required=True)
args.add_argument("--same-allocations", action="store_true", help="require zero allocation deltas on every input")
a = args.parse_args()
a.out.mkdir(exist_ok=True, parents=True)
d = runpy.run_path("tests/proof/codec_benchmark/measure.py")
inputs = {**d["PACKED_CASES"], **d["SHUFFLED_CASES"]}
n = 1024
target = {f"{order}_{k}_8" for order in ("packed", "shuffled") for k in ("int32", "uint32")}
if a.same_allocations:
    target.clear()
records = []
errors = []
with (a.out / "counts.csv").open("w", newline="") as output:
    writer = csv.writer(output, lineterminator="\n")
    writer.writerow(("case", "operation", "backend", "iterations", "allocation_calls",
                     "requested_bytes", "calls_per_op", "bytes_per_op", "checksum", "wire_fnv1a64"))
    for case in inputs:
        for op in ("parse_owned", "read_all", "round_trip"):
            versions = (("before", a.before, "pbrs"), ("candidate", a.candidate, "pbrs"),
                        ("prost", a.candidate, "prost"))
            counts = {}
            keys = set()
            for label, binary, backend in versions:
                cmd = ["pbrs-codec-proof", case, backend, op, str(n), "1"]
                r = json.loads(subprocess.check_output(cmd, executable=str(binary.resolve())))
                assert r["allocation_instrumentation"] and r["semantic_prechecks"]
                assert (r["case"], r["operation"], r["backend"]) == (case, op, backend)
                keys.add((r["checksum"], r["wire_fnv1a64"], r["wire_bytes"], r["input_count"]))
                sample, = r["samples"]
                assert sample["iterations"] == n
                calls, size = sample["allocation_calls"], sample["requested_bytes"]
                counts[label] = calls, size
                writer.writerow((case, op, label, n, calls, size, calls/n, size/n,
                                 r["checksum"], r["wire_fnv1a64"]))
                records.append({"version":label,"command":cmd,"result":r})
            delta = tuple(b - c for b,c in zip(counts["before"], counts["candidate"]))
            expected = (n, n*32) if case in target and op == "read_all" else (0, 0)
            if delta != expected or len(keys) != 1:
                errors.append((case, op, delta, expected, keys))
            if delta != (0,0):
                print(case, op, {key:(c/n,s/n) for key,(c,s) in counts.items()})
(a.out / "counts.json").write_text(json.dumps(records) + "\n")
if errors:
    raise SystemExit(f"Unexpected controls: {errors}")
print(f"{3*len(inputs)} operations verified, including all {len(target)} expected reductions")
