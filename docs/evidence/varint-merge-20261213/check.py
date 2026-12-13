"""Extend the PK-19a input matrix to every protobuf varint width."""
import argparse
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "scalar-merge-20261213"))
import report
from report import measure, tails

measure.CASES.update({f"width{w}": 500_000 for w in range(1, 11)})
measure.CASES["mixed1"] = 15_000

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--export", type=Path, help="create devloop/1 reports from the archived samples")
    group.add_argument("--capture", choices=["base", "trial", "paired", "long"])
    args = parser.parse_args()
    if args.export:
        import devloop

        devloop.HERE = HERE
        args.export.mkdir()
        devloop.export(args.export, "base", "2b9ccd49ee899978186e6a52f40a85a5168f22da")
        devloop.export(args.export, "trial", "8a8681824f7bc4dd8e7021816c5833776933ca3d")
    elif args.capture in tails.BUILDS:
        report.snapshot(args.capture)
    elif args.capture:
        name = args.capture
        report.select_run(name)
        measure.capture(Path(name + ".csv"), "trial")
        sys.argv[1:] = [name + "-tails.json.gz", "--capture"]
        tails.main(tuple(measure.CASES), ".time")
    else:
        report.verify()
