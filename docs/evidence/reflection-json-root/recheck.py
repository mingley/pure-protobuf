"""Alternate both binaries and rotate inputs for possible timing losses."""
import argparse
import os
from pathlib import Path
from runpy import run_path
from statistics import median

from results import ENTRY, HERE, check, load

# Reuse the previous eight-block schedule, including its isolated lookup controls.
schedule = run_path(str(ENTRY / "recheck.py"))
controls = {"json", "zero", "nested", "one", "many", "ignore-16-asc", "ignore-16-desc",
            "known-16-asc", "known-16-desc", "reject-many", "sparse", "reject-one",
            "FieldNameDuplicate", "FieldNameDuplicateDifferentCasing1",
            "FieldNameDuplicateDifferentCasing2"}


def run(folder):
    first = load(HERE / "data.json.gz")
    root = folder.resolve() if folder else HERE
    second = load(root / ("data.json.gz" if folder else "repeat.json.gz"))
    check(first)
    check(second)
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
    args = cli.parse_args()
    run(args.capture)
