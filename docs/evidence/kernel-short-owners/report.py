"""Validate the two complete CSVs and print per-case CPU and lifetime tables."""
from collections import defaultdict
import csv
import gzip
from pathlib import Path
from statistics import median
import sys

from screen import METRICS, ROLES, STAGES, schedule


def rows(root, name):
    path = root / (name + ".csv")
    stream = path.open() if path.exists() else gzip.open(str(path) + ".gz", "rt")
    with stream:
        yield from csv.DictReader(stream)


def memory(root):
    groups = defaultdict(dict)
    for row in rows(root, "heap"):
        key = row["allocator"], row["case"], row["mode"]
        item = row["role"], row["stage"]
        assert item not in groups[key]
        groups[key][item] = {k: int(row[k]) for k in METRICS}
    assert len(groups) == 2 * 51
    for group in groups.values():
        assert len(group) == len(ROLES) * len(STAGES)
        for role in ROLES:
            prev = {k: 0 for k in METRICS}
            for stage in STAGES:
                data = group[role, stage]
                assert all(data[k] >= prev[k] for k in ("calls", "requested", "peak", "peak_usable"))
                assert data["live"] <= data["peak"] <= data["requested"]
                assert data["live"] <= data["usable"] <= data["peak_usable"]
                if role == "repeat":
                    base = group["base", stage]
                    assert all(data[k] == base[k] for k in ("calls", "requested", "peak", "live"))
                prev = data
        assert group["upb", "drop"]["live"] == group["upb", "drop"]["usable"] == 0
    return groups


def timings(root, heap):
    groups = defaultdict(dict)
    for row in rows(root, "timing"):
        key = row["allocator"], row["case"], row["mode"], row["operation"]
        block = int(row["block"])
        order = row["order"].split("/")
        assert sorted(order) == sorted(ROLES)
        rows_in_block = groups[key].setdefault(block, {})
        role = row["role"]
        assert role == order[len(rows_in_block)]
        assert int(row["batch_p99_ns"]) >= int(row["batch_p50_ns"]) > 0
        ns = int(row["cpu_ns"]) / (256 * int(row["batch"]))
        assert ns > 0
        rows_in_block[role] = ns
    expected = set()
    for allocator in ("glibc", "jemalloc"):
        inputs = [(case, mode) for kind, case, mode in heap if kind == allocator]
        assert len(inputs) == 51
        expected.update((allocator, *operation) for operation in schedule(inputs))
    assert set(groups) == expected
    for blocks in groups.values():
        assert sorted(blocks) == list(range(8))
        for role in ROLES:
            assert sorted(list(row).index(role) for row in blocks.values()) == [0, 0, 1, 1, 2, 2, 3, 3]
    return groups


def cpu_table(groups, allocator):
    print(f"## {allocator} CPU time\n")
    print("Median process CPU ns/op, medians of within-block ratios and paired wins out of eight. "
          "A win against Rust requires beating both baseline runs.\n")
    print("| Case | Edits | Operation | Base | Repeat | Compact | C | Base / compact | Repeat / compact | C / compact | Wins vs Rust | Wins vs C |")
    print("|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
    for (kind, name, mode, op), blocks in sorted(groups.items()):
        if kind != allocator:
            continue
        runs = blocks.values()
        times = [f"{median(r[k] for r in runs):,.1f}" for k in ROLES]
        ratios = [f"{median(r[k] / r['compact'] for r in runs):.3f}×"
                  for k in ("base", "repeat", "upb")]
        wins = sum(r["compact"] < min(r["base"], r["repeat"]) for r in runs)
        beats_c = sum(r["compact"] < r["upb"] for r in runs)
        print("| " + name, mode, op, *times, *ratios, f"{wins}/8", f"{beats_c}/8", sep=" | ", end=" |\n")
    print()


def heap_table(groups, allocator):
    print(f"## {allocator} heap\n")
    print("Each cell lists baseline Rust, compact Rust and C. Calls are increments in each "
          "clone. Peak bytes span the lifecycle. Live bytes include every remaining owner.\n")
    print("| Case | Edits | Clone calls | Reclone calls | Peak requested | Peak usable | After donor drop | After clear | After drop |")
    print("|---|---|---:|---:|---:|---:|---:|---:|---:|")
    for (kind, name, mode), group in sorted(groups.items()):
        if kind != allocator:
            continue

        def cell(stage, metric, prior=None):
            return " / ".join(f"{group[k, stage][metric] - (group[k, prior][metric] if prior else 0):,}"
                              for k in ("base", "compact", "upb"))

        print("| " + name, mode, cell("clone", "calls", "edit"),
              cell("reclone", "calls", "drop_source"), cell("drop", "peak"),
              cell("drop", "peak_usable"), cell("drop_source", "live"),
              cell("clear", "live"), cell("drop", "live"), sep=" | ", end=" |\n")
    print()


if __name__ == "__main__":
    directory = Path(sys.argv[1])
    heap = memory(directory)
    samples = timings(directory, heap)
    print("# Repeated bytes and strings after edits\n")
    for kind in ("glibc", "jemalloc"):
        cpu_table(samples, kind)
        heap_table(heap, kind)
