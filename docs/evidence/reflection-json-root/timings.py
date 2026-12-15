"""Measure p99 spikes and two parser controls against a repeated baseline."""
import argparse
import os
from pathlib import Path
import sys

from results import ENTRY, HERE, check, load

# Reuse the 24-block schedule. Each block runs the base twice.
sys.path.insert(0, str(ENTRY))
import paired as schedule

schedule.PAIRS = [
    ("many", "ignore-16-desc", "p99", -1),
    ("parse.nested", "parse.child", "p99", -1),
    ("parse.google-json", "parse.google-proto", "CPU", 1),
]

if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--capture", type=Path, help="second build directory")
    args = cli.parse_args()
    folder = args.capture.resolve() if args.capture else HERE
    reference = load(folder / ("data.json.gz" if args.capture else "repeat.json.gz"))
    check(reference)
    if args.capture:
        os.chdir(folder)
        schedule.capture(folder)
    data = load(folder / "paired.json.gz")
    assert set(data["hashes"]) == {"before/clocked", "after/clocked", "cases.txt"}
    for path, digest in data["hashes"].items():
        assert reference["binaries"].get(path, reference["inputs"].get(path)) == digest
    schedule.report(data)
