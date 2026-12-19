"""Replay the preliminary read comparisons from replay.sh screens."""

import csv
import itertools
import json
import random
import subprocess
import sys
from pathlib import Path
from statistics import median

CASES = """
packed_uint32_1 packed_int32_1 packed_bool_1 packed_bool_256 packed_bool_8
shuffled_uint32_256 shuffled_uint32_8 shuffled_uint32_16 shuffled_int32_256
shuffled_int32_8 shuffled_int32_16 shuffled_wide_256 shuffled_wide_8
shuffled_sint32_256 shuffled_sint64_256 shuffled_uint64_256 packed_256
packed_int32_256 packed_int32_8 packed_uint32_256 packed_uint32_8
packed_sint32_256 packed_sint64_256 packed_uint64_256
""".split()


def probe(root, name, case, role, operation, n):
    binary = "before" if role == "prost" else role
    backend = "prost" if role == "prost" else "pbrs"
    cmd = [root / f"{binary}-{name}", case, backend, operation, str(n), "1"]
    data = json.loads(subprocess.check_output(cmd))
    sample, = data["samples"]
    assert data["semantic_prechecks"] and sample["iterations"] == n
    digest = data["checksum"], data["wire_fnv1a64"]
    if name == "counts":
        return digest, sample["allocation_calls"] / n, sample["requested_bytes"] / n
    return digest, sample["cpu_ns"] / n


def screen(root, trial):
    allocations = {}
    for case in CASES:
        for op in ("read_all", "parse_owned", "round_trip"):
            control = probe(root, "counts", case, "before", op, 1024)
            assert control == probe(root, "counts", case, trial, op, 1024)
            if op == "read_all":
                allocations[case] = control[1:]

    rng = random.Random(562023609)
    blocks = {case: [] for case in CASES}
    roles = ("before", trial, "prost")
    for order in itertools.permutations(roles):
        cases = CASES.copy()
        rng.shuffle(cases)
        for case in cases:
            n = 16384 if case.endswith("_256") else 65536
            results = {k: probe(root, "cpu", case, k, "read_all", n) for k in order}
            assert len({digest for digest, _ in results.values()}) == 1
            blocks[case].append({k: ns for k, (_, ns) in results.items()})

    for case in sorted(CASES):
        data = blocks[case]
        times = [round(median(b[k] for b in data), 2) for k in roles]
        ratios = []
        for ref in ("before", "prost"):
            values = [b[ref] / b[trial] for b in data]
            ratios.extend([round(median(values), 4), sum(x > 1 for x in values)])
        yield [trial, case, len(data), *times, *ratios, *allocations[case]]


if __name__ == "__main__":
    output = Path(sys.argv[1])
    with (output / "screens.csv").open("w", newline="") as out:
        writer = csv.writer(out, lineterminator="\n")
        writer.writerow([
            "trial", "case", "blocks", "before_ns", "current_ns", "prost_ns",
            "cpu_before_over_current", "wins_vs_before", "cpu_prost_over_current",
            "wins_vs_prost", "allocations", "requested_bytes",
        ])
        for name in ("fresh", "mixed", "lane"):
            writer.writerows(screen(output, name))
