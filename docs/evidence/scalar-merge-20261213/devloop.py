"""Map the saved merge measurements to devloop/1 for the stock comparator."""
import csv
import gzip
import json
from pathlib import Path
from statistics import median
import sys

from report import load, measure

# This exports the archived Linux run only. The runner has no stock merge cell.
HERE = Path(__file__).resolve().parent
HOST = dict(os="linux", arch="x86_64", cpu="AMD EPYC 9V74 80-Core Processor",
            rustc="rustc 1.100.0 (0ef1bc386 2026-11-09)", perf=False, strace=True, valgrind=True)
SKIP = dict(status="not_run", data=dict(reason="no syscall capture for the merge window"))


def measured(value, unit):
    return dict(status="measured", data=dict(value=value, unit=unit))


def export(out, name, revision):
    snapshot = load(HERE / (name + ".json"))
    variant = "base" if name == "base" else "new"
    cells = []
    with gzip.open(HERE / "paired.csv.gz", "rt", newline="") as f:
        timed = [r for r in csv.DictReader(f)
                 if r["mode"] == "cpu" and r["peer"] == "pbrs" and r["variant"] == variant]
    for case, n in measure.CASES.items():
        sample = snapshot[case]
        wall = [int(r["wall_ns"]) / n for r in timed if r["case"] == case]
        if len(wall) != 16:
            raise ValueError("expected 16 paired timing blocks")
        cells.append(dict(
            id="codec.pbrs.merge." + case, kind="codec", codec="pbrs", iters=n, repeats=len(wall),
            instructions=measured(sample["ir"], "instructions per op"),
            instruction_method="callgrind (1000 - 500) / 500",
            allocs=measured(sample["calls"], "allocations per op"),
            alloc_bytes=measured(sample["bytes"], "requested bytes per op"),
            wall_ns=measured(median(wall), "ns per op (secondary)"), syscalls=SKIP, locks=SKIP,
        ))
    with (out / (name + ".json")).open("x") as f:
        json.dump(dict(schema="devloop/1", host=HOST, devloop_commit=revision, cells=cells), f)
        f.write("\n")


if __name__ == "__main__":
    folder = Path(sys.argv[1])
    folder.mkdir()
    export(folder, "base", "be667318cb2385ece9b24e01fc930ffb69937e2a")
    export(folder, "trial", "2baf2faf30dfccd4c2a8a6a1c7b72c14cf87f1ca")
