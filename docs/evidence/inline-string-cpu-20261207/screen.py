"""Run paired codec-proof binaries on a single Linux CPU, or summarize the saved process samples."""
import argparse
import csv
import gzip
import itertools
import json
import os
from pathlib import Path
import random
from statistics import mean, median
import subprocess

CASES = ("rpc_sparse_path", "rpc_path_ascii3", "rpc_path_ascii23", "rpc_path_unicode9",
         "rpc_path_unicode23", "rpc_path_ascii24", "rpc_sparse", "rpc_mixed")
OPS = ("parse_owned", "read_all")
ROWS = [("pbrs", case, op) for case, op in itertools.product(CASES, OPS)]
ROWS += [("prost", "rpc_sparse_path", op) for op in OPS]
PAIRS = 8


def plan():
    rng = random.Random(682)
    first = {row: rng.randrange(2) for row in ROWS}
    for pair in range(PAIRS):
        rows = ROWS.copy()
        rng.shuffle(rows)
        for row in rows:
            variants = ["base", "candidate"]
            if (pair + first[row]) % 2:
                variants.reverse()
            for slot, variant in enumerate(variants):
                yield pair, slot, variant, *row


def capture(where, binaries, core):
    os.sched_setaffinity(0, {core})
    fixtures = {}
    with where.open("x") as f:
        out = csv.writer(f, lineterminator="\n")
        out.writerow(("pair", "slot", "variant", "backend", "case", "op", "wire_bytes", "wire_fnv1a64",
                      "checksum", "iterations", "cpu1_ns", "cpu2_ns", "cpu3_ns", "wall1_ns", "wall2_ns", "wall3_ns"))
        for pair, slot, variant, backend, case, op in plan():
            count = 25_000 if case == "rpc_mixed" else 250_000
            cmd = [binaries / variant, case, backend, op, str(count), "3"]
            result = json.loads(subprocess.check_output(cmd))
            assert result["semantic_prechecks"] and not result["allocation_instrumentation"]
            assert (result["case"], result["backend"], result["operation"]) == (case, backend, op)
            fingerprint = tuple(result[k] for k in ("wire_bytes", "wire_fnv1a64", "checksum"))
            assert fingerprint == fixtures.setdefault(case, fingerprint)
            samples = result["samples"]
            assert len(samples) == 3 and all(s["iterations"] == count for s in samples)
            out.writerow((pair, slot, variant, backend, case, op, *fingerprint, count,
                          *(s["cpu_ns"] for s in samples), *(s["wall_ns"] for s in samples)))
            f.flush()


def summarize(where):
    with (gzip.open(where, "rt") if where.suffix == ".gz" else where.open()) as f:
        rows = list(csv.DictReader(f))
    timings = {}
    fixtures = {}
    for record, planned in zip(rows, plan(), strict=True):
        pair, slot, variant, backend, case, op = planned
        assert [record[k] for k in ("pair", "slot", "variant", "backend", "case", "op")] == list(map(str, planned))
        fingerprint = tuple(record[k] for k in ("wire_bytes", "wire_fnv1a64", "checksum"))
        assert fingerprint == fixtures.setdefault(case, fingerprint)
        ns = mean(int(record[f"cpu{i}_ns"]) for i in (1, 2, 3)) / int(record["iterations"])
        timings[(backend, case, op, variant, pair)] = ns
    for backend, case, op in ROWS:
        base, candidate = ([timings[backend, case, op, v, p] for p in range(PAIRS)] for v in ("base", "candidate"))
        ratios = [c / b for b, c in zip(base, candidate, strict=True)]
        print(f"{backend:5} {case:20} {op:11} {median(base):6.2f} {median(candidate):6.2f}"
              f"   {median(ratios):6.3f} ({sum(r < 1 for r in ratios)}/{PAIRS})"
              f"  [{min(ratios):.3f}, {max(ratios):.3f}]")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("samples", type=Path)
    parser.add_argument("--binaries", type=Path)
    parser.add_argument("--cpu", type=int)
    opts = parser.parse_args()
    if opts.binaries:
        if opts.cpu is None:
            parser.error("--binaries requires --cpu")
        if opts.samples.suffix == ".gz":
            parser.error("capture to a .csv path first")
        capture(opts.samples, opts.binaries.resolve(), opts.cpu)
    summarize(opts.samples)
