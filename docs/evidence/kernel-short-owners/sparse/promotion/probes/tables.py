"""Validate all blocked samples and print the two probe tables."""
from collections import defaultdict
import csv
import gzip
from pathlib import Path
from statistics import median
import sys

from probe import ALLOCATORS, CASES, schedule, screen


def read(root):
    path = root / "samples.csv"
    stream = path.open() if path.exists() else gzip.open(str(path) + ".gz", "rt")
    groups = defaultdict(dict)
    with stream:
        for row in csv.DictReader(stream):
            case, mode, op = row["case"], row["mode"], row["operation"]
            key = row["allocator"], case, mode, op, int(row["writes"])
            block = groups[key].setdefault(int(row["block"]), {})
            order = row["order"].split("/")
            role = row["role"]
            assert sorted(order) == sorted(screen.ROLES)
            assert order[:len(block)] == list(block) and role == order[len(block)]
            assert int(row["batch_p99_ns"]) >= int(row["batch_p50_ns"]) > 0
            batch = int(row["batch"])
            iterations = int(row["iterations"])
            if op in {"local", "remote"}:
                assert batch == 8 and iterations == 128
            else:
                assert batch == 4096 // CASES[case] and iterations == 256
            block[role] = int(row["cpu_ns"]) / (iterations * batch)
            assert block[role] > 0
    assert set(groups) == {(kind, *op) for kind in ALLOCATORS for op in schedule()}
    for blocks in groups.values():
        assert sorted(blocks) == list(range(8))
        for role in screen.ROLES:
            assert sorted(list(row).index(role) for row in blocks.values()) == [0, 0, 1, 1, 2, 2, 3, 3]
    return groups


def table(groups, kind, drop):
    title = "Destruction" if drop else "Parse and edit, then separate clone"
    print(f"## {title} · {kind}\n")
    print("| Case | Positions | Writes | Operation | Base | Repeat | Promotion | C | Base / promotion | Repeat / promotion | C / promotion | Wins vs Rust | Wins vs C |")
    print("|---|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
    for case, mode, op, writes in schedule():
        if (op in {"local", "remote"}) != drop:
            continue
        runs = groups[kind, case, mode, op, writes].values()
        times = [f"{median(r[k] for r in runs):,.1f}" for k in screen.ROLES]
        ratios = [f"{median(r[k] / r['compact'] for r in runs):.3f}×"
                  for k in ("base", "repeat", "upb")]
        wins = sum(r["compact"] < min(r["base"], r["repeat"]) for r in runs)
        beats_c = sum(r["compact"] < r["upb"] for r in runs)
        print("| " + case, mode, writes, op, *times, *ratios,
              f"{wins}/8", f"{beats_c}/8", sep=" | ", end=" |\n")
    print()


if __name__ == "__main__":
    data = read(Path(sys.argv[1]))
    print("# Clustered edits and worker disposal\n")
    print("Median thread CPU ns/message and median within-block ratios. A Rust win "
          "requires beating both identical baseline runs in the same block. "
          "Local and remote are separately timed. Destruction excludes "
          "preparation and inter-thread transfer.\n")
    for disposal in (False, True):
        for allocator in ALLOCATORS:
            table(data, allocator, disposal)
