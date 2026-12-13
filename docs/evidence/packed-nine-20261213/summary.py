"""Compare the unchanged decoder and the trial against the faster linked Prost.

Run after replay.sh checks the complete per-peer matrix and iteration counts.
Require both captures for a repeated result. Keep the overlapping groups separate.
"""
import csv
import gzip
import json
from pathlib import Path
from statistics import median


def load(path):
    path = Path(path)
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt") as f:
        return json.load(f)


def compare(folder, run):
    path = Path(folder, run + ".csv")
    if not path.exists():
        path = path.with_suffix(".csv.gz")
    opener = gzip.open if path.suffix == ".gz" else open
    values = {}
    with opener(path, "rt", newline="") as f:
        for row in csv.DictReader(f):
            if row["mode"] == "cpu":
                key = row["case"], int(row["block"]), row["variant"], row["peer"]
                values[key] = [int(row[k]) / int(row["iters"]) for k in ("cpu_ns", "wall_ns")]

    result = {}
    for case in sorted({key[0] for key in values}):
        def series(variant, peer):
            return [values[case, i, variant, peer] for i in range(16)]

        def ratios(left, right):
            return [median(a[c] / b[c] for a, b in zip(left, right, strict=True)) for c in (0, 1)]

        base, trial = (series(v, "pbrs") for v in ("base", "new"))
        first, second = (series(v, "prost") for v in ("base", "new"))
        faster = [list(map(min, a, b)) for a, b in zip(first, second, strict=True)]
        result[folder + "/" + case] = (ratios(faster, base), ratios(faster, trial),
                                       ratios(base, trial), ratios(first, second))
    return result


def summarize(folders):
    runs = ("paired", "long")
    data = [{k: v for d in folders for k, v in compare(d, run).items()} for run in runs]
    print("Median ratios in each block series. CPU and elapsed time pairs.")
    print("run    case                             Prost/base      Prost/trial      base/trial     Prost drift")
    for k in data[0]:
        for run, rows in zip(runs, data, strict=True):
            print(f"{run:6} {k:31}", *(f"{a:7.4f} {b:7.4f}" for a, b in rows[k]))
    for i, label in enumerate(("base", "trial")):
        at_goal = [k for k in data[0] if all(min(d[k][i]) >= 3 for d in data)]
        lost = [k for k in data[0] if all(min(d[k][i]) < 1 for d in data)]
        print(label, "out of", len(data[0]), "at 3x", len(at_goal), "below parity", len(lost))
        print("3x", *at_goal)
        print("below parity", *lost)
    slower = [k for k in data[0] if all(min(d[k][2]) < 1 / 1.01 for d in data)]
    print("Repeated slowdown over 1% vs base", len(slower), *slower)
    print("Prost shifts over 2% per capture",
          *[sum(any(abs(t - 1) > 0.02 for t in v[3]) for v in d.values()) for d in data])


def main():
    for variant in map(Path, ("inline", "loop", "after", ".")):
        trace = load(variant / "trace.json")
        if load(variant / "linked.json")["sha256"]["controls/joint.time"] != trace["sha256"]:
            raise ValueError(f"profile mismatch in {variant}")
        print("Joint profile", variant, trace)
    for folder in map(Path, ("controls", "segments", "groups")):
        first, second = (load(folder / (run + ".json")) for run in ("paired", "long"))
        if first["sha256"] != second["sha256"] or first["cpu"] == second["cpu"]:
            raise ValueError(f"expected the same binaries on two CPUs in {folder}")
    counts = load("separate.json")
    linked = load("controls/paired.json")["sha256"]
    if counts["sha256"] != {k: v for k, v in linked.items() if k.endswith(".time")}:
        raise ValueError("profile mismatch in separate consumers")
    print("Separate profiles", counts)
    tails = [load(f"controls/{run}-tails.json.gz") for run in ("paired", "long")]
    if tails[0]["sha256"] != tails[1]["sha256"] or tails[0]["cpu"] == tails[1]["cpu"]:
        raise ValueError("expected the same latency binaries on two CPUs")
    summarize(("controls", "segments"))
    summarize(("groups",))


if __name__ == "__main__":
    main()
