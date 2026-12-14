"""Check and summarize the saved measurements or a fresh measure.py capture."""
import argparse
from collections import Counter
import gzip
import json
from math import ceil, isfinite
from pathlib import Path
from statistics import median

from measure import CASES, STUDIES, TIMED, base

HERE = Path(__file__).resolve().parent


def check(ok, reason):
    if not ok:
        raise ValueError(reason)


def validate(data):
    builds = data["allocations"]
    study = data.get("study", "original")
    check(study in STUDIES, "unknown study")
    labels, trials = STUDIES[study]
    check(set(builds) == set(labels) and set(data["timing"]) == set(trials), "missing builds")
    check(builds["current"]["sha256"] == builds["prost"]["sha256"], "unexpected peer executable")
    for build in builds.values():
        rows = build["rows"]
        check(len(rows) == len(CASES), "allocation count")
        for mode, n, op in CASES:
            row = rows[f"{mode}{n} {op}"]
            check(all(type(row[k]) is int and row[k] >= 0 for k in ("calls", "bytes")), "allocations")
            if (mode, n, op) in base["PROFILE"]:
                check(isfinite(row["instructions"]) and row["instructions"] > 0, "profile")
    for trial, runs in data["timing"].items():
        check([r["seed"] for r in runs] == [4133, 4134], "missing run")
        labels = ("current", trial, "prost")
        for run in runs:
            cpus = run["cpus"]
            check(len(cpus) == len(set(cpus)) == 2 and cpus == runs[0]["cpus"], "CPU assignments")
            check(run["sha256"] == {b: builds[b]["sha256"]["time"] for b in labels[:2]}, "binary")
            expected = Counter((cpu, mode, n, op, block, b, 4096 if n >= 32 else 32768)
                               for cpu in cpus for mode, n, op in TIMED
                               for block in range(8) for b in labels)
            check(Counter(tuple(r[:7]) for r in run["rows"]) == expected, "unpaired samples")
            check(all(len(r) == 9 and min(r[7:]) > 0 for r in run["rows"]), "timing")
            tails = Counter((cpu, op, b) for cpu in cpus for op in ("read", "write") for b in labels)
            check(Counter(tuple(r[:3]) for r in run["tails"]) == tails, "tail cells")
            check(all(len(r[3]) == 4096 and min(r[3]) >= 0 for r in run["tails"]), "tail samples")


def span(values):
    values = list(values)
    return f"{min(values):.3f}–{max(values):.3f}"


def report(data, case, tails=False):
    validate(data)
    builds, _ = STUDIES[data.get("study", "original")]
    allocations = data["allocations"]
    names = allocations["current"]["rows"]
    if case is None:
        keys = ["sharehighbefore5 parse", "sharehighafter5 parse", "sharehighdouble5 parse",
                "sharehighsixteen5 parse", "sharehighonly256 parse"]
    else:
        keys = [name for name in names if case == "all" or name.split()[0] == case]
    if not keys:
        raise ValueError(f"unknown case {case}")
    print(f"{len(names)} inputs and operations. Increases / decreases vs current")
    for label in builds[1:-1]:
        changes = []
        for k in ("calls", "bytes"):
            diff = [allocations[label]["rows"][name][k] - names[name][k] for name in names]
            changes.append(f"{k} {sum(v > 0 for v in diff)}/{sum(v < 0 for v in diff)}")
        print(label, *changes)
    print("Case and operation, then calls/bytes/instructions for", *builds)
    for key in keys:
        cells = [allocations[b]["rows"][key] for b in builds]
        print(key, *(f"{c['calls']}/{c['bytes']}/{c.get('instructions', '-')}" for c in cells))
    for trial, runs in data["timing"].items():
        print(trial, "throttles", sum(r["throttles"] for r in runs))
        print("Elapsed then CPU. Current ns, trial/current, Prost/current. Lower times win.")
        cells = [{tuple(r[:6]): r[6:] for r in run["rows"]} for run in runs]
        for m, n, op in TIMED:
            key = f"{m}{n} {op}"
            if key not in keys:
                continue
            groups = [[{b: values[cpu, m, n, op, i, b] for b in ("current", trial, "prost")}
                       for i in range(8)] for values in cells for cpu in runs[0]["cpus"]]
            line = []
            for j in (2, 1):
                line.append(span(median(v["current"][j] / v["current"][0] for v in group) for group in groups))
                for b in (trial, "prost"):
                    line.append(span(median(v[b][j] / v["current"][j] for v in group) for group in groups))
            print(key, *line)
        if tails:
            print("sharehighafter5 individual times in ns, including clock overhead")
            for r in runs:
                for cpu, op, b, samples in r["tails"]:
                    ordered = sorted(samples)
                    print(r["seed"], cpu, op, b, "p50", ordered[2047], "p99", ordered[ceil(.99 * 4096) - 1])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", help="one input such as sharehighsixteen5, or all")
    parser.add_argument("--tails", action="store_true", help="include the five-child read and write tails")
    parser.add_argument("--repeat", action="store_true", help="use the second saved capture")
    parser.add_argument("--terminal", action="store_true", help="show the terminal payload trial")
    parser.add_argument("--results", type=Path, help="fresh JSON from measure.py")
    args = parser.parse_args()
    if args.results:
        if args.repeat or args.terminal:
            parser.error("--results selects its own study and capture")
        raw = args.results.read_bytes()
    else:
        if args.terminal:
            saved = "terminal-repeat.json.gz" if args.repeat else "terminal.json.gz"
        else:
            saved = "repeat.json.gz" if args.repeat else "samples.json.gz"
        raw = gzip.decompress((HERE / saved).read_bytes())
    report(json.loads(raw), args.case, args.tails)
