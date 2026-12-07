"""Report CPU or wall ns/op and per-operation heap requests and retained bytes."""
import argparse
import csv
import gzip
import json
from pathlib import Path
from statistics import median


def read_heap(path):
    with path.open() as stream:
        return list(csv.DictReader(stream))


def summaries(root, clock):
    with gzip.open(root / "timings.csv.gz", "rt") as stream:
        samples = list(csv.DictReader(stream))
    assert len(samples) == 1024
    cases = list(dict.fromkeys(row["case"] for row in samples))
    routes = ("descriptor", "pool", "foreign", "peer")
    all_records = {}
    for row in samples:
        key = row["case"], row["build"], row["route"], int(row["capture"]), int(row["block"])
        assert key not in all_records
        all_records[key] = int(row[clock]) / int(row["iterations"])
    for build in ("base", "candidate"):
        print(f"{build}: median {clock} per operation (descriptor / supplied pool / foreign pool / peer)")
        for case in cases:
            times = []
            for route in routes:
                observations = [all_records[case, build, route, capture, block] for capture in range(2) for block in range(8)]
                times.append(median(observations))
            print(f"{case:24}" + " ".join(f"{value:9.2f}" for value in times))
        print("Warm heap requests / requested bytes per operation, same route order")
        heap = read_heap(root / f"{build}-alloc.csv")
        for case in cases:
            columns = []
            for route in routes:
                rows = [r for r in heap if r["stage"] == case and r["route"] == route]
                assert sorted(int(r["iterations"]) for r in rows) == [256, 512]
                values = {(int(r["requests"]) / int(r["iterations"]), int(r["requested_bytes"]) / int(r["iterations"])) for r in rows}
                assert len(values) == 1
                assert all(r["requested_bytes"] == r["returned_bytes"] for r in rows)
                reqs, size = values.pop()
                columns.append(f"{reqs:.0f}/{size:.0f}")
            print(f"{case:24} " + " ".join(f"{value:>9}" for value in columns))
        print("Table construction and replacement, net retained bytes over the measured batch")
        for row in heap:
            if row["route"] in ("first-table", "warm-table", "post-warm", "drop-pool"):
                net = int(row["requested_bytes"]) - int(row["returned_bytes"])
                print(row["stage"], row["route"], row["iterations"], net)
    for capture, ends in json.loads((root / "cgroup.json").read_text()).items():
        times = {end: dict(line.split() for line in values.splitlines()) for end, values in ends.items()}
        delta = int(times["after"]["nr_throttled"]) - int(times["before"]["nr_throttled"])
        print(f"Capture {int(capture) + 1} recorded {delta} cgroup throttles")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("folder", type=Path)
    cli.add_argument("--clock", choices=("cpu_ns", "wall_ns"), default="cpu_ns")
    args = cli.parse_args()
    summaries(args.folder, args.clock)
