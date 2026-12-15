"""Alternate both binaries and rotate inputs for possible timing losses."""
import argparse
import os
from pathlib import Path
from runpy import run_path
from statistics import median

from results import ENTRY, HERE, check, load

# Reuse the previous eight-block schedule, including its isolated lookup controls.
schedule = run_path(str(ENTRY / "recheck.py"))
controls = {"json", "one", "many", "nested", "empty", "skip-null-first", "skip-int-last",
            "skip-big-first", "skip-escaped-last", "skip-array-first", "skip-array-last",
            "skip-object-first", "skip-object-last", "known-16-asc", "ignore-16-desc"}


def run(folder, trial):
    here = HERE / "trial" if trial else HERE
    first = load(here / "data.json.gz")
    root = folder.resolve() if folder else here
    second = load(root / ("data.json.gz" if folder else "repeat.json.gz"))
    check(first, trial)
    check(second, trial)
    losses = set(schedule["losses"](first["trials"] + second["trials"]))
    keys = controls | {key.removeprefix("parse.") for kind, key, _ in losses if kind == "reads"}
    if folder:
        os.chdir(root)
        schedule["capture"](root, keys, second)
    data = load(root / "recheck.json.gz")
    assert [t["cpu"] for t in data["trials"]] == ["3", "4"]
    assert set(data["binaries"]) == {arm + "/" + binary for arm in ("before", "after")
                                     for binary in ("clocked", "index-clocked")}
    for name, digest in data["binaries"].items():
        assert second["binaries"][name] == digest
    for t in data["trials"]:
        assert len(t["blocks"]) == 8
        print("CPU", t["cpu"], "throttled periods",
              t["end"]["nr_throttled"] - t["start"]["nr_throttled"])
        for kind, key in sorted({(k, n) for k, n, _ in losses} | {("reads", n) for n in controls}):
            deltas = []
            for label, pos in (("CPU", 1), ("p50", -2), ("p99", -1)):
                before, after = [median(b[kind][a][key][pos] for b in t["blocks"])
                                 for a in ("before", "after")]
                mark = "*" if (kind, key, label) in losses else ""
                deltas.append(f"{label} {after/before-1:+.1%}{mark}")
            print(kind, key, *deltas)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--capture", type=Path, help="second build directory")
    cli.add_argument("--trial", action="store_true", help="check the first map loop")
    args = cli.parse_args()
    run(args.capture, args.trial)
