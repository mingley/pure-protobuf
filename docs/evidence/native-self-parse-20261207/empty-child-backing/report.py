#!/usr/bin/env python3
"""Report the public generated-consumer CPU and allocation results."""
import argparse
import csv
import hashlib
import io
import json
from pathlib import Path
from statistics import median
import tarfile

HERE = Path(__file__).resolve().parent
TRIALS = ["boxed", "first", "narrow", "swapped", "unchanged"]


def load_rows(data):
    return list(csv.DictReader(io.StringIO(data.decode())))


def report_one(name, rows):
    samples = {}
    for r in rows:
        key = (r["case"], r["source"], r["backend"], r["mode"], r["run"])
        loops = int(r["iterations"])
        values = tuple(int(r[c]) / loops for c in ["total_cpu_ns", "calls", "request_bytes", "checksum"])
        samples.setdefault(key, []).append(values)

    def batch(case, source, route, mode, run):
        result = samples[(case, source, route, mode, run)]
        if len(result) != (6 if mode == "time" else 1):
            raise ValueError(f"incomplete {name} sample")
        return result

    print(f"\n{name}: case source, shipping / comparison / Prost ns, paired CPU changes (%, two runs), heap calls/bytes")
    for case, source in dict.fromkeys((r["case"], r["source"]) for r in rows):
        routes = ["trial", "base", "prost"] if name == "swapped" else ["base", "trial", "prost"]
        times = {r: [v[0] for k in ["0", "1"] for v in batch(case, source, r, "time", k)] for r in routes}
        counts = [batch(case, source, r, "counts", "0")[0] for r in routes]
        for r, control in zip(routes, counts):
            other = batch(case, source, r, "counts", "1")[0]
            if control[1:] != other[1:] or control[3] != counts[0][3]:
                raise ValueError(f"allocator or semantic disagreement for {case} {source}")
        lhs, rhs = (times[r] for r in routes[:2])
        changes = [100 * (y / x - 1) for x, y in zip(lhs, rhs)]
        durations = " ".join(f"{median(times[r]):.2f}" for r in routes)
        allocations = " ".join(f"{c[1]:.0f}/{c[2]:.0f}" for c in counts)
        print(f"{case} {source} {durations} {median(changes[:6]):+.1f} {median(changes[6:]):+.1f} {allocations}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--all", action="store_true", help="include held trials and unchanged type placements")
    parser.add_argument("--raw", type=Path, help="read a rebuilt capture directory")
    args = parser.parse_args()
    pins = json.loads((HERE / "environment.json").read_text())["raw_files"]
    if args.raw:
        files = {p.name: p.read_bytes() for p in args.raw.iterdir() if p.is_file()}
    else:
        with tarfile.open(HERE / "observations.tar.gz") as archive:
            files = {member.name: archive.extractfile(member).read() for member in archive.getmembers()}
        for name, digest in pins.items():
            if hashlib.sha256(files[name]).hexdigest() != digest:
                raise ValueError(f"capture changed: {name}")
    for name in TRIALS if args.all else ["boxed"]:
        report_one(name, load_rows(files[f"raw-{name}.csv"]))
    forward = load_rows(files["forward.csv"])
    print("\n32 KiB known trace: route median_cpu_ns alloc_calls requested_bytes")
    for route in dict.fromkeys(r["route"] for r in forward):
        rows = [r for r in forward if r["route"] == route]
        times = [int(r["cpu_ns"]) / int(r["iterations"]) for r in rows if r["mode"] == "time"]
        counts = [(int(r["calls"]) / int(r["iterations"]), int(r["bytes"]) / int(r["iterations"]))
                  for r in rows if r["mode"] == "counts"]
        if len(times) != 10 or len(counts) != 2 or counts[0] != counts[1]:
            raise ValueError(f"incomplete forwarding control for {route}")
        print(route, f"{median(times):.2f}", *map(int, counts[0]))
    if args.all:
        print("\nPublic merge scratch slot", files["backing.out"].decode(), sep="\n")


if __name__ == "__main__":
    main()
