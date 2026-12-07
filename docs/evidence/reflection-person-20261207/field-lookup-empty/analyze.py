"""Analyze the two counterbalanced captures and verify their coverage."""
import argparse
import csv
import gzip
import json
import statistics
from collections import defaultdict
from pathlib import Path


def read_observations(directory, clock):
    samples = defaultdict(dict)
    cases = []
    with gzip.open(directory / "timings.csv.gz", "rt") as stream:
        for row in csv.DictReader(stream):
            name = row["case"]
            if name not in cases:
                cases.append(name)
            key = name, int(row["capture"]), row["build"], row["backend"]
            block = int(row["block"])
            assert block not in samples[key]
            samples[key][block] = int(row[clock]) / int(row["iters"])
    for name in cases:
        for capture in range(2):
            for build in ("base", "candidate"):
                for backend in ("native", "peer"):
                    assert set(samples[name, capture, build, backend]) == set(range(8))
    return cases, samples


def paired_delta(before, after):
    changes = [100 * (after[block] / value - 1) for block, value in before.items()]
    return statistics.median(changes), sum(change < 0 for change in changes)


def allocation_totals(directory, cases):
    archived = directory.parent.parent / "allocations.csv.gz"
    records = defaultdict(dict)
    if archived.exists():
        with gzip.open(archived, "rt") as stream:
            for row in csv.DictReader(stream):
                if row["study"] == directory.name:
                    key = row["stage"], row["build"], row["peer"]
                    records[key][int(row["iterations"])] = tuple(int(row[col]) for col in ("requests", "requested_bytes", "frees"))
    else:
        for file in sorted(directory.glob("*alloc.csv")):
            build = file.name.split("-")[0]
            with file.open() as stream:
                for row in csv.DictReader(stream):
                    key = row["stage"], build, row["peer"]
                    records[key][int(row["iterations"])] = tuple(int(row[col]) for col in ("requests", "requested_bytes", "frees"))
    print("heap requests / bytes requested / frees per operation")
    print("case                            native baseline and candidate; peer baseline and candidate")
    for case in cases:
        values = []
        for backend in ("native", "peer"):
            for build in ("base", "candidate"):
                rows = records[case, build, backend]
                assert set(rows) == {256, 512}, (case, build, backend)
                assert tuple(2 * count for count in rows[256]) == rows[512]
                assert all(count % 256 == 0 for count in rows[256])
                values.append("/".join(str(count // 256) for count in rows[256]))
        print(f"{case:30}  " + "   ".join(values))


def summarize(directory, clock, show_heap):
    cases, samples = read_observations(directory, clock)
    print(f"{directory.name} / {clock} per iteration")
    print("case                          baseline candidate peer-1 peer-2    paired deltas (wins/8); retained-peer drift")
    for case in cases:
        medians = []
        for build, backend in [("base", "native"), ("candidate", "native"), ("base", "peer"), ("candidate", "peer")]:
            values = [value for capture in range(2) for value in samples[case, capture, build, backend].values()]
            medians.append(statistics.median(values))
        deltas = []
        for backend in ("native", "peer"):
            for capture in range(2):
                before = samples[case, capture, "base", backend]
                after = samples[case, capture, "candidate", backend]
                change, wins = paired_delta(before, after)
                deltas.append(f"{change:+.1f}%({wins})" if backend == "native" else f"{change:+.1f}%")
        times = " ".join(f"{value:7.2f}" for value in medians)
        print(f"{case:30} {times}    " + " ".join(deltas))
    cpu_records = json.loads((directory / "cgroup.json").read_text())
    for capture, ends in cpu_records.items():
        readings = {end: dict(line.split() for line in counters.splitlines()) for end, counters in ends.items()}
        events = int(readings["after"]["nr_throttled"]) - int(readings["before"]["nr_throttled"])
        print(f"Capture {int(capture) + 1} recorded {events} cgroup throttling event(s)")
    if show_heap:
        allocation_totals(directory, cases)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--clock", choices=("cpu_ns", "wall_ns"), default="cpu_ns")
    parser.add_argument("--allocations", action="store_true")
    arguments = parser.parse_args()
    summarize(arguments.directory.resolve(), arguments.clock, arguments.allocations)
