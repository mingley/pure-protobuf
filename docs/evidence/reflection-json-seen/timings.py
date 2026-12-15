"""Recheck selected changes against a repeated, unchanged baseline in the same blocks."""
import argparse
import os
from pathlib import Path
import sys

from results import ENTRY, HERE, check, load

# Use the same 24 blocks per placement and all six program orders from PK-18ae.
sys.path.insert(0, str(ENTRY))
import paired as schedule

# The first pair differs by two bytes in the ignored name. The next
# reverses key order. The last compares literal and aliased duplicates.
schedule.PAIRS = [
    ("one", "ignore-2-asc", "CPU", 1),
    ("parse.one", "parse.ignore-2-asc", "p50", -2),
    ("ignore-8-desc", "ignore-8-asc", "p99", -1),
    ("parse.FieldNameDuplicate", "parse.FieldNameDuplicateDifferentCasing1", "p50", -2),
    ("FieldNameDuplicate", "FieldNameDuplicateDifferentCasing1", "p50", -2),
]


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--capture", type=Path, help="second build directory")
    group = cli.add_mutually_exclusive_group()
    group.add_argument("--trial", action="store_true")
    group.add_argument("--parser", action="store_true", help="compare identical JSON on different policies")
    args = cli.parse_args()
    folder = args.capture.resolve() if args.capture else (HERE / "trial" if args.trial else HERE)
    reference = load(folder / ("data.json.gz" if args.capture else "repeat.json.gz"))
    check(reference, args.trial)
    if args.parser:
        # Both policies pass identical bytes to json::parse.
        schedule.PAIRS = [
            ("parse.reject-many", "parse.many", "CPU", 1),
            ("parse.empty", "parse.null", "CPU", 1),
            ("parse.declared-upper", "parse.declared-json", "CPU", 1),
            ("reject-many", "many", "CPU", 1),
        ]
        folder = folder / "parser"
        if args.capture:
            folder.mkdir()
            for name in ("before", "after", "cases.txt", "grpc.fds", "legacy.fds", "data.json.gz"):
                (folder / name).symlink_to(folder.parent / name)
    if args.capture:
        os.chdir(folder)
        schedule.capture(folder)
    data = load(folder / "paired.json.gz")
    for path, digest in data["hashes"].items():
        assert reference["binaries"].get(path, reference["inputs"].get(path)) == digest
    schedule.report(data)
