"""Check the work limits for the discarded versions, with optional remeasurement."""
from pathlib import Path
import argparse
import gzip
import json

import borrow


def load(path):
    with gzip.open(path) as f:
        data = json.load(f)
    if data["base"] != borrow.suite.collect.BASE:
        raise ValueError(f"unexpected revision in {path}")
    return data["rows"]


def work(row):
    (small, large), (first, second) = row
    assert large == [2 * n for n in small]
    return (second - first) / 500, small[0] / 500, small[1] / 500


def check(path, previous, fresh):
    rows = load(path)
    if fresh:
        rows = dict(borrow.suite.collect.profile(k) for k in rows)
    losses = 0
    for key, row in rows.items():
        before, after = work(previous[key]), work(row)
        over = any(b > a * 1.01 for a, b in zip(before, after))
        losses += over
        if over or key.split("/")[0] in {"latefirst9", "lateagain9", "lateforward9"}:
            print(key, before, after, f"{after[0] / before[0] - 1:+.2%}")
    print(path.name, losses, "over limit out of", len(rows))


if __name__ == "__main__":
    held = borrow.HERE / "held"
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--measure", help="run this version from its new/ directory",
                        choices=[p.name.removesuffix(".json.gz") for p in held.glob("*.json.gz")])
    args = parser.parse_args()
    before = load(borrow.HERE / "old/work.json.gz")
    before.update(load(borrow.HERE / "controls/old/work.json.gz"))
    before.update(load(borrow.HERE / "private/old/work.json.gz"))
    names = [held / f"{args.measure}.json.gz"] if args.measure else sorted(held.glob("*.json.gz"))
    for name in names:
        check(name, before, args.measure is not None)
