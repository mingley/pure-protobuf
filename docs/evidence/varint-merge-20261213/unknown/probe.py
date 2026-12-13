"""Measure generated merges within pbrs, including retained unknown fields."""
import argparse
import gzip
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scalar-merge-20261213"))
import report
from report import measure, tails

SPLITS = {f"split{i}": 15_000 for i in (1, 2, 4, 8, 16, 80)}
CONTROLS = dict(empty1=500_000, one1=500_000, unknown1=100_000, wrong1=75_000,
                group1=50_000, mixed1=75_000, truncated1=75_000, mismatch1=75_000)
measure.CASES = {**SPLITS, **CONTROLS}


def select(group, name):
    cases = SPLITS if group == "known" else CONTROLS
    factor = 1 if name == "paired" else 4
    measure.CASES = {c: factor * n for c, n in cases.items()}
    measure.MODES = {"cpu": 16}
    measure.PEERS = tails.PEERS = ("pbrs", "prost") if group == "known" else ("pbrs",)


def capture(name):
    for group in ("known", "controls"):
        select(group, name)
        path = Path(group)
        path.mkdir(exist_ok=True)
        prefix = path / name
        measure.capture(prefix.with_suffix(".csv"), "trial")
        latency = tails.capture(tuple(measure.CASES), ".time")
        for row in latency["rows"]:
            row[-1].sort()
        with gzip.GzipFile(path / (name + "-tails.json.gz"), "xb", mtime=0) as out:
            out.write(json.dumps(latency, separators=(",", ":")).encode())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    args = parser.add_mutually_exclusive_group(required=True)
    args.add_argument("--snapshot", choices=["base", "trial"])
    args.add_argument("--capture", choices=["paired", "long"])
    opts = parser.parse_args()
    if opts.snapshot:
        report.snapshot(opts.snapshot)
    else:
        capture(opts.capture)


if __name__ == "__main__":
    main()
