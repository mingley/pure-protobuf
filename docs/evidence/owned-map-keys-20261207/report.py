#!/usr/bin/env python3
"""Verify the frozen observations and display every timed operation and allocation count."""
import argparse
from collections import defaultdict
import csv
import gzip
import hashlib
import io
import json
from pathlib import Path
from statistics import median

from capture import CASES, ROUTES

HERE = Path(__file__).resolve().parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("observations", nargs="?", type=Path)
    args = parser.parse_args()
    if args.observations is None:
        raw = gzip.decompress((HERE / "observations.csv.gz").read_bytes())
        expected = json.loads((HERE / "host.json").read_text())["raw_sha256"]
        if hashlib.sha256(raw).hexdigest() != expected:
            raise ValueError("frozen CSV hash mismatch")
    else:
        raw = args.observations.read_bytes()
    time, counts = defaultdict(dict), defaultdict(dict)
    sizes = defaultdict(set)
    common_iterations = defaultdict(set)
    for row in csv.DictReader(io.StringIO(raw.decode())):
        case = tuple(int(row[k]) for k in ("unique", "inserts", "width"))
        key = (case, row["tag"], row["route"])
        block = int(row["block"])
        n = int(row["iterations"])
        size, leftover = divmod(int(row["wire_bytes"]), n)
        if leftover or size <= 0:
            raise ValueError(f"invalid wire size for {key}")
        sizes[case].add(size)
        if row["mode"] == "time":
            if block in time[key] or int(row["calls"]) or int(row["requested_bytes"]):
                raise ValueError(f"invalid timing row for {key}")
            common_iterations[case].add(n)
            time[key][block] = int(row["cpu_ns"]) / n
        elif row["mode"] == "counts":
            calls, c = divmod(int(row["calls"]), n)
            requested, b = divmod(int(row["requested_bytes"]), n)
            if n != 4 * block or block in counts[key] or c or b:
                raise ValueError(f"invalid count row for {key}")
            counts[key][block] = (calls, requested)
        else:
            raise ValueError(f"unknown mode {row['mode']}")
    expected_keys = {(case, *route) for case in CASES for route in ROUTES}
    if set(time) != expected_keys or set(counts) != expected_keys:
        raise ValueError("missing or unexpected fixture/route")
    print("unique inserts width tag route cpu_ns calls requested_bytes wire_bytes")
    for case in CASES:
        if len(sizes[case]) != 1 or len(common_iterations[case]) != 1:
            raise ValueError(f"unequal work or output length for {case}")
        for tag, route in ROUTES:
            key = (case, tag, route)
            if set(time[key]) != set(range(1, 7)) or set(counts[key]) != {1, 2}:
                raise ValueError(f"missing process blocks for {key}")
            if counts[key][1] != counts[key][2]:
                raise ValueError(f"allocation slopes disagree for {key}")
            if route in ("proto", "tree-proto") and tag == "after":
                old = counts[(case, "base", route)][1]
                new = counts[key][1]
                extra = case[1] if case[2] >= 96 else 0
                if (old[0] - new[0], old[1] - new[1]) != (extra, extra * case[2]):
                    raise ValueError(f"unexpected key-copy allocation delta for {key}")
            print(*case, tag, route, f"{median(time[key].values()):.1f}",
                  *counts[key][1], *sizes[case])


if __name__ == "__main__":
    main()
